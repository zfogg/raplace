use crate::{
    command::{self, Shell, Spec},
    encoding::Encoding,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ignore::WalkBuilder;
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, ErrorKind, Write},
    path::{Component, Path, PathBuf},
};

mod layout;
#[cfg(test)]
mod tests;

pub const DEFAULT_RECUR_LIMIT: usize = 6;

const STARTER: &str = r#"# Raplace reads paths relative to the project root.
env = [".env", ".env.local"]

[[template]]
root = "template"
output = "."

[value]
project = "example"

# [import]
# certificate = "cert/public.pem"
# payload = { path = "payload.bin", encoding = "binary" }
# payload_text = { path = "payload.b64", decode = "base64", encoding = "utf8" }
# header = { base64 = "AP8=" }

# [data]
# options = "config/options.json"

# [command]
# version = { run = ["git", "describe", "--tags", "--long", "--dirty", "--always"], trim = true }
"#;

pub fn create(
    path: Option<&Path>,
    input: &mut impl BufRead,
    output: &mut impl Write,
    prompt: &mut impl Write,
) -> Result<()> {
    let Some(path) = path else {
        output.write_all(STARTER.as_bytes())?;
        return Ok(());
    };
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            if !confirm(input, prompt, format_args!("Overwrite {}?", path.display()))? {
                return Ok(());
            }
            crate::render::write(path, STARTER.as_bytes())
        }
        Ok(_) => bail!("expected a regular file at {}", path.display()),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(STARTER.as_bytes())?;
            file.persist_noclobber(path)
                .with_context(|| format!("creating {}", path.display()))?;
            Ok(())
        }
        Err(error) => Err(error).with_context(|| format!("checking {}", path.display())),
    }
}

fn confirm(
    input: &mut impl BufRead,
    prompt: &mut impl Write,
    question: std::fmt::Arguments<'_>,
) -> Result<bool> {
    write!(prompt, "{question} [y/N] ")?;
    prompt.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    let answer = answer.trim();
    Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

fn merge(base: &mut toml::Table, overlay: toml::Table, root: bool) {
    use toml::Value::{Array, Table};
    for (key, value) in overlay {
        match (base.get_mut(&key), value) {
            (Some(Table(old)), Table(new))
                if root && matches!(key.as_str(), "import" | "command") =>
            {
                old.extend(new)
            }
            (Some(Table(old)), Table(new)) if !root || key != "shell" => merge(old, new, false),
            (Some(Array(old)), Array(new)) if root && key == "template" => old.extend(new),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "sources")]
    template: Vec<Source>,
    #[serde(default = "layers")]
    env: Vec<PathBuf>,
    #[serde(default)]
    value: Map<String, Value>,
    #[serde(default)]
    import: BTreeMap<String, Import>,
    #[serde(default)]
    data: BTreeMap<String, PathBuf>,
    #[serde(default)]
    command: BTreeMap<String, Spec>,
    shell: Option<Shell>,
    #[serde(skip)]
    command_origins: BTreeMap<String, PathBuf>,
    #[serde(skip)]
    input_files: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Import {
    Text(PathBuf),
    File(FileImport),
    Inline(InlineImport),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileImport {
    path: PathBuf,
    #[serde(default)]
    encoding: Encoding,
    decode: Option<Decode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decode {
    Base64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InlineImport {
    base64: String,
    encoding: Option<Encoding>,
}

impl Import {
    fn read(self, root: &Path, home: Option<&Path>, key: &str) -> Result<(Encoding, Vec<u8>)> {
        let (path, encoding, decode) = match self {
            Self::Text(path) => (path, Encoding::Utf8, None),
            Self::File(FileImport {
                path,
                encoding,
                decode,
            }) => (path, encoding, decode),
            Self::Inline(InlineImport { base64, encoding }) => {
                let bytes = decode_base64(base64.into_bytes(), key)?;
                return Ok((encoding.unwrap_or(Encoding::Binary), bytes));
            }
        };
        let path = if let Ok(tail) = path.strip_prefix("~") {
            relative(tail)?;
            home.context("cannot resolve the home directory")?
                .join(tail)
        } else {
            relative(&path)?;
            root.join(path)
        };
        let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let bytes = match decode {
            Some(Decode::Base64) => {
                decode_base64(bytes, key).with_context(|| format!("decoding {}", path.display()))?
            }
            None => bytes,
        };
        Ok((encoding, bytes))
    }
}

fn decode_base64(mut bytes: Vec<u8>, key: &str) -> Result<Vec<u8>> {
    bytes.retain(|byte| !byte.is_ascii_whitespace());
    STANDARD
        .decode(bytes)
        .map_err(|_| anyhow::anyhow!("invalid base64 for import {key}"))
}

pub struct Values {
    text: Map<String, Value>,
    structured: BTreeMap<String, Data>,
    binary: BTreeMap<String, Vec<u8>>,
    has_config_value: bool,
}

struct Data {
    value: minijinja::Value,
    digest: blake3::Hash,
    has_nonascii_text: bool,
}

impl Values {
    pub fn has_config_value(&self) -> bool {
        self.has_config_value
    }

    pub fn digest(&self, encoding: Encoding) -> Result<String> {
        let mut hash = blake3::Hasher::new();
        hash.update(concat!("Raplace renderer 2 / ", env!("CARGO_PKG_VERSION"), "\0").as_bytes());
        hash.update(encoding.name().as_bytes());
        hash.update(&serde_json::to_vec(&self.text)?);
        hash.update(&(self.structured.len() as u64).to_le_bytes());
        for (key, data) in &self.structured {
            hash.update(&(key.len() as u64).to_le_bytes());
            hash.update(key.as_bytes());
            hash.update(data.digest.as_bytes());
        }
        for (key, bytes) in &self.binary {
            hash.update(&(key.len() as u64).to_le_bytes());
            hash.update(key.as_bytes());
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        Ok(hash.finalize().to_hex().to_string())
    }

    pub fn template_values(self, encoding: Encoding) -> Result<minijinja::Value> {
        use minijinja::{Value as Template, value::ValueKind};
        if encoding != Encoding::Binary {
            ensure!(
                self.binary.is_empty(),
                "binary imports require --encoding=binary"
            );
        }

        fn text(input: String, encoding: Encoding) -> String {
            if encoding == Encoding::Binary && !input.is_ascii() {
                encoding.source(input.as_bytes()).unwrap().into_owned()
            } else {
                input
            }
        }

        fn value(input: Value, encoding: Encoding) -> minijinja::Value {
            use minijinja::Value as Template;
            match input {
                Value::Null => Template::from(()),
                Value::Bool(boolean) => Template::from(boolean),
                Value::String(string) => Template::from(text(string, encoding)),
                Value::Array(items) => items
                    .into_iter()
                    .map(|item| value(item, encoding))
                    .collect(),
                Value::Object(map) => map
                    .into_iter()
                    .map(|(key, item)| (text(key, encoding), value(item, encoding)))
                    .collect(),
                Value::Number(number) => Template::from_serialize(number),
            }
        }

        fn lift(value: Template) -> Result<Template> {
            Ok(match value.kind() {
                ValueKind::String => {
                    Template::from(text(value.as_str().unwrap().to_owned(), Encoding::Binary))
                }
                ValueKind::Map => value
                    .try_iter()?
                    .map(|key| {
                        let item = value.get_item(&key)?;
                        Ok((lift(key)?, lift(item)?))
                    })
                    .collect::<Result<Template>>()?,
                ValueKind::Seq => value.try_iter()?.map(lift).collect::<Result<Template>>()?,
                _ => value,
            })
        }

        let textual = self
            .text
            .into_iter()
            .map(|(key, item)| (text(key, encoding), value(item, encoding)));
        let binary = self.binary.into_iter().map(|(key, bytes)| {
            let bytes = Encoding::Binary.source(&bytes).unwrap().into_owned();
            (text(key, encoding), minijinja::Value::from(bytes))
        });
        let structured = self.structured.into_iter().map(|(key, data)| {
            let value = if encoding == Encoding::Binary && data.has_nonascii_text {
                lift(data.value)?
            } else {
                data.value
            };
            Ok((text(key, encoding), value))
        });
        textual.chain(binary).map(Ok).chain(structured).collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    root: PathBuf,
    #[serde(default)]
    output: PathBuf,
}

pub struct Sources(Vec<Source>);

pub struct SourcePlan {
    pub outputs: BTreeMap<PathBuf, PathBuf>,
    pub includes: Vec<PathBuf>,
}

fn sources() -> Vec<Source> {
    vec![Source {
        root: "template".into(),
        output: PathBuf::new(),
    }]
}

fn layers() -> Vec<PathBuf> {
    vec![".env".into(), ".env.local".into()]
}

pub fn relative(path: &Path) -> Result<()> {
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        bail!(
            "expected a repository-relative path, got {}",
            path.display()
        );
    }
    Ok(())
}

pub fn text(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

impl Config {
    pub fn input_files(
        &self,
        root: &Path,
        overlay: &[PathBuf],
        home: Option<&Path>,
    ) -> Result<Vec<PathBuf>> {
        let mut paths = self.input_files.clone();
        paths.extend(self.data.values().map(|path| root.join(path)));
        paths.extend(self.env.iter().chain(overlay).map(|path| root.join(path)));
        for import in self.import.values() {
            let path = match import {
                Import::Text(path) => Some(path),
                Import::File(file) => Some(&file.path),
                Import::Inline(_) => None,
            };
            if let Some(path) = path {
                let path = if let Ok(tail) = path.strip_prefix("~") {
                    home.context("cannot resolve import without home directory")?
                        .join(tail)
                } else {
                    root.join(path)
                };
                paths.push(path);
            }
        }
        Ok(paths)
    }

    pub fn take_sources(&mut self) -> Sources {
        Sources(std::mem::take(&mut self.template))
    }

    pub fn root(cli: &crate::Cli) -> Result<(PathBuf, PathBuf)> {
        let start = cli.root.canonicalize()?;
        ensure!(
            start.is_dir(),
            "project starting path must be a directory: {}",
            start.display()
        );
        if !cli.config_types.contains(Kind::Project) {
            return Ok((start.clone(), start));
        }
        if let Some(root) = layout::project_root(&start)? {
            return Ok((root, start));
        }
        ensure!(
            cli.config_file.is_some() || cli.config_dir.is_some(),
            "no project config found from {} to the filesystem root; omit project from --config-types to render without it",
            start.display()
        );
        Ok((start.clone(), start))
    }

    pub fn load(
        cli: &crate::Cli,
        root: &Path,
        start: &Path,
        home: Option<&Path>,
        input: &mut impl BufRead,
        prompt: &mut impl Write,
    ) -> Result<Self> {
        let paths = layout::paths(
            root,
            cli.config_file.as_deref(),
            cli.config_dir.as_deref(),
            home,
            layout::Discovery {
                types: cli.config_types,
                start: Some(start),
                recur_limit: cli.config_dir_recur_limit,
            },
            |from, to| {
                writeln!(prompt, "Expected the main config at {}.", to.display())?;
                confirm(
                    input,
                    prompt,
                    format_args!("Move {} to {}?", from.display(), to.display()),
                )
            },
        )?;
        let mut config = Self::read(&paths)?;
        config.input_files = paths;
        if cli.config_types == Types::PROJECT {
            config.env.clear();
        }
        Ok(config)
    }

    fn read(paths: &[PathBuf]) -> Result<Self> {
        let mut merged = toml::Table::new();
        let mut command_origins = BTreeMap::new();
        let layers: Vec<Result<_>> = paths
            .par_iter()
            .map(|path| {
                let source = text(path)?;
                let table: toml::Table = toml::from_str(&source)
                    .with_context(|| format!("parsing {}", path.display()))?;
                let config = Config::deserialize(toml::Value::Table(table.clone()))
                    .with_context(|| format!("validating {}", path.display()))?;
                Ok((table, config.command))
            })
            .collect();
        for (path, layer) in paths.iter().zip(layers) {
            let (table, commands) = layer?;
            command_origins.extend(commands.into_keys().map(|name| (name, path.clone())));
            merge(&mut merged, table, true);
        }
        let mut config = Config::deserialize(toml::Value::Table(merged))
            .context("validating merged configuration")?;
        config.command_origins = command_origins;
        Ok(config)
    }

    pub fn context(
        self,
        root: &Path,
        overlay: &[PathBuf],
        home: Option<&Path>,
        cache: &crate::cache::Location,
        command_options: command::Options<'_>,
    ) -> Result<Values> {
        let mut values = self.value;
        let mut structured = BTreeMap::new();
        let mut binary = BTreeMap::new();
        for (key, path) in self.data {
            relative(&path)?;
            let path = root.join(path);
            let data = text(&path)?;
            let is_toml = path.extension().is_some_and(|ext| ext == "toml");
            let value = if is_toml {
                toml::from_str(&data).with_context(|| format!("parsing {}", path.display()))?
            } else {
                serde_json::from_str(&data)
                    .with_context(|| format!("parsing {}", path.display()))?
            };
            let digest = blake3::hash(data.as_bytes());
            let has_nonascii_text =
                !data.is_ascii() || data.contains("\\u") || (is_toml && data.contains("\\U"));
            values.remove(&key);
            structured.insert(
                key,
                Data {
                    value,
                    digest,
                    has_nonascii_text,
                },
            );
        }
        for (key, import) in self.import {
            let (encoding, bytes) = import.read(root, home, &key)?;
            structured.remove(&key);
            match encoding {
                Encoding::Binary => {
                    values.remove(&key);
                    binary.insert(key, bytes);
                }
                Encoding::Utf8 | Encoding::Ascii => {
                    if encoding == Encoding::Ascii {
                        ensure!(bytes.is_ascii(), "expected ASCII bytes for import {key}");
                    }
                    let value = String::from_utf8(bytes)
                        .with_context(|| format!("validating {encoding} for import {key}"))?;
                    values.insert(key, Value::String(value));
                }
            }
        }
        for (key, value) in command::resolve(
            self.command,
            &self.command_origins,
            self.shell.as_ref(),
            root,
            cache,
            command_options,
        )? {
            structured.remove(&key);
            binary.remove(&key);
            values.insert(key, Value::String(value));
        }
        let mut has_config_value =
            !values.is_empty() || !structured.is_empty() || !binary.is_empty();
        for (index, layer) in self.env.iter().chain(overlay).enumerate() {
            let explicit = overlay.contains(layer);
            let path = root.join(layer);
            let file = match fs::File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && !explicit => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("opening {}", path.display()));
                }
            };
            for pair in dotenvy::Iter::new(file) {
                // Dotenv parser errors can contain the input line, including credentials.
                let (key, value) = pair
                    .map_err(|_| anyhow::anyhow!("invalid dotenv syntax in {}", path.display()))?;
                has_config_value |= index < self.env.len();
                binary.remove(&key);
                structured.remove(&key);
                values.insert(key, Value::String(value));
            }
        }
        Ok(Values {
            text: values,
            structured,
            binary,
            has_config_value,
        })
    }
}

impl Sources {
    pub fn discover(
        &self,
        root: &Path,
        cache: &crate::cache::Location,
        output: &Path,
    ) -> Result<SourcePlan> {
        let groups: Result<Vec<_>> = self
            .0
            .par_iter()
            .map(|source| {
                relative(&source.root)?;
                relative(&source.output)?;
                let start = root.join(&source.root);
                let start = match start.canonicalize() {
                    Ok(path) => path,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Ok(Vec::new());
                    }
                    Err(error) => return Err(error.into()),
                };
                if !start.starts_with(root) || !start.is_dir() {
                    bail!(
                        "template root must be a directory inside the repository: {}",
                        start.display()
                    );
                }
                let cache = cache.to_owned();
                let skip_output = (output != root && output != start && output.starts_with(&start))
                    .then(|| output.to_owned());
                let mut files = Vec::new();
                for entry in WalkBuilder::new(&start)
                    .hidden(false)
                    .follow_links(false)
                    .parents(true)
                    .git_global(false)
                    .filter_entry(move |entry| {
                        entry.file_name() != ".git"
                            && !cache.excludes_source(entry.path())
                            && skip_output
                                .as_ref()
                                .is_none_or(|output| entry.path() != output)
                    })
                    .build()
                {
                    let entry = entry?;
                    if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                        continue;
                    }
                    let path = entry.path();
                    if path.extension().is_some_and(|ext| ext == "jinja") {
                        files.push((path.strip_prefix(root)?.to_owned(), None));
                        continue;
                    }
                    if path.extension().is_none_or(|ext| ext != "j2") {
                        continue;
                    }
                    let target = source
                        .output
                        .join(path.strip_prefix(&start)?.with_extension(""));
                    if target.extension().is_some_and(|ext| ext == "j2")
                        || target.file_name().is_none()
                    {
                        bail!("invalid template output for {}", path.display());
                    }
                    files.push((path.strip_prefix(root)?.to_owned(), Some(target)));
                }
                Ok(files)
            })
            .collect();
        let mut targets = BTreeMap::new();
        let mut inputs = BTreeMap::new();
        let mut includes = std::collections::BTreeSet::new();
        for (input, target) in groups?.into_iter().flatten() {
            let Some(target) = target else {
                includes.insert(input);
                continue;
            };
            let target: PathBuf = target
                .components()
                .filter(|p| !matches!(p, Component::CurDir))
                .collect();
            let key = if cfg!(windows) {
                target.to_string_lossy().to_lowercase()
            } else {
                target.to_string_lossy().into_owned()
            };
            if targets.insert(key, input.clone()).is_some()
                || inputs.insert(input, target.clone()).is_some()
            {
                bail!("duplicate template mapping for {}", target.display());
            }
        }
        for target in inputs.values() {
            cache.check_output(output, target)?;
            for parent in target.ancestors().skip(1) {
                let key = if cfg!(windows) {
                    parent.to_string_lossy().to_lowercase()
                } else {
                    parent.to_string_lossy().into_owned()
                };
                if targets.contains_key(&key) {
                    bail!(
                        "template output conflicts with a file in its parent path: {}",
                        target.display()
                    );
                }
            }
        }
        Ok(SourcePlan {
            outputs: inputs,
            includes: includes.into_iter().collect(),
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    System = 1,
    User = 2,
    Parent = 4,
    Project = 8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Types(u8);

impl Types {
    pub const PROJECT: Self = Self(Kind::Project as u8);
    pub const USER_SYSTEM: Self = Self(Kind::System as u8 | Kind::User as u8);
    const KINDS: [(Kind, &str); 4] = [
        (Kind::System, "system"),
        (Kind::User, "user"),
        (Kind::Parent, "parent"),
        (Kind::Project, "project"),
    ];

    pub fn contains(self, kind: Kind) -> bool {
        self.0 & kind as u8 != 0
    }
}

impl Default for Types {
    fn default() -> Self {
        Self(Self::USER_SYSTEM.0 | Self::PROJECT.0)
    }
}

impl std::str::FromStr for Types {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let mut types = Self(0);
        for token in value.split(',').map(str::trim) {
            let (kind, _) = Self::KINDS
                .into_iter()
                .find(|(_, name)| *name == token)
                .with_context(|| {
                    format!(
                        "unknown config type {token:?}; choose system, user, parent, or project"
                    )
                })?;
            types.0 |= kind as u8;
        }
        Ok(types)
    }
}

impl std::fmt::Display for Types {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let selected = Self::KINDS
            .into_iter()
            .filter(|(kind, _)| self.contains(*kind))
            .map(|(_, name)| name)
            .collect::<Vec<_>>();
        f.write_str(&selected.join(","))
    }
}
