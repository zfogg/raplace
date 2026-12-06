use anyhow::{Context, Result, bail};
use ignore::WalkBuilder;
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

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
    import: BTreeMap<String, PathBuf>,
    #[serde(default)]
    data: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    root: PathBuf,
    #[serde(default)]
    output: PathBuf,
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
    pub fn load(path: &Path) -> Result<Self> {
        toml::from_str(&text(path)?).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn context(self, root: &Path, overlay: &[PathBuf]) -> Result<Value> {
        let mut values = self.value;
        for (key, path) in self.data {
            relative(&path)?;
            let path = root.join(path);
            let data = text(&path)?;
            let value = if path.extension().is_some_and(|ext| ext == "toml") {
                toml::from_str(&data).with_context(|| format!("parsing {}", path.display()))?
            } else {
                serde_json::from_str(&data)
                    .with_context(|| format!("parsing {}", path.display()))?
            };
            values.insert(key, value);
        }
        for (key, path) in self.import {
            relative(&path)?;
            values.insert(key, Value::String(text(&root.join(path))?));
        }
        for layer in self.env.iter().chain(overlay) {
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
                values.insert(key, Value::String(value));
            }
        }
        Ok(Value::Object(values))
    }

    pub fn discover(
        &self,
        root: &Path,
        cache: &Path,
        output: &Path,
    ) -> Result<BTreeMap<PathBuf, PathBuf>> {
        let groups: Result<Vec<_>> = self
            .template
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
                            && entry.path() != cache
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
                    files.push((path.strip_prefix(root)?.to_owned(), target));
                }
                Ok(files)
            })
            .collect();
        let mut targets = BTreeMap::new();
        let mut inputs = BTreeMap::new();
        for (input, target) in groups?.into_iter().flatten() {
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
        Ok(inputs)
    }
}
