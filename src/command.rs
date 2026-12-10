use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

mod shell;
mod watch;

pub use shell::Shell;
use shell::{Environment, Invocation};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    run: Run,
    shell: Option<Shell>,
    #[serde(default)]
    cache: bool,
    #[serde(default)]
    watch: Vec<String>,
    #[serde(default)]
    watch_env: Vec<String>,
    #[serde(default)]
    trim: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Run {
    Shell(String),
    Argv(Vec<String>),
}

#[derive(Deserialize, Serialize)]
struct Entry {
    spec: String,
    inputs: watch::Snapshot,
    stdout: String,
}

#[derive(Default)]
pub struct Options {
    pub refresh: bool,
    pub project_only: bool,
    pub verify_content: bool,
}

pub fn resolve(
    commands: BTreeMap<String, Spec>,
    origins: &BTreeMap<String, PathBuf>,
    default_shell: Option<&Shell>,
    root: &Path,
    cache: &crate::cache::Location,
    options: Options,
) -> Result<BTreeMap<String, String>> {
    let store_path = cache.directory.join("commands.json");
    let mut store: BTreeMap<String, Entry> = if commands.values().any(|spec| spec.cache) {
        match fs::read(&store_path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(error) if error.kind() == ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", store_path.display()));
            }
        }
    } else {
        BTreeMap::new()
    };
    let mut changed = false;
    let environment = Environment::new(options.project_only);
    let mut executables = BTreeMap::new();
    let values = commands
        .into_iter()
        .map(|(key, spec)| {
            let origin = &origins[&key];
            let mut resolve_one = || -> Result<String> {
                let shell = match &spec.run {
                    Run::Shell(_) => {
                        Some(environment.select(spec.shell.as_ref().or(default_shell))?)
                    }
                    Run::Argv(_) => {
                        ensure!(
                            spec.shell.is_none(),
                            "shell only applies when run is a string"
                        );
                        None
                    }
                };
                if !spec.cache {
                    return spec.execute(root, &environment, shell.as_ref(), None);
                }
                let base = origin
                    .parent()
                    .context("configuration path has no parent directory")?;
                let inputs = watch::snapshot(base, &spec.watch, cache, options.verify_content)?;
                let mut identity = blake3::Hasher::new();
                identity.update(b"Raplace command cache v3\0");
                for path in [root, origin] {
                    let bytes = path.as_os_str().as_encoded_bytes();
                    identity.update(&(bytes.len() as u64).to_le_bytes());
                    identity.update(bytes);
                }
                identity.update(&serde_json::to_vec(&spec)?);
                let program = match (&spec.run, &shell) {
                    (Run::Argv(args), _) => {
                        Path::new(args.first().context("run must include an executable")?)
                    }
                    (_, Some(shell)) => {
                        shell.hash(&mut identity)?;
                        shell.program()
                    }
                    _ => unreachable!("shell scripts have a selected shell"),
                };
                let executable = environment.resolve(root, program)?;
                let digest = match executables.get(&executable) {
                    Some(digest) => *digest,
                    None => {
                        let digest = blake3::hash(&fs::read(&executable).with_context(|| {
                            format!("reading executable {}", executable.display())
                        })?);
                        executables.insert(executable.clone(), digest);
                        digest
                    }
                };
                let bytes = executable.as_os_str().as_encoded_bytes();
                identity.update(&(bytes.len() as u64).to_le_bytes());
                identity.update(bytes);
                identity.update(digest.as_bytes());
                for name in &spec.watch_env {
                    ensure!(
                        !name.is_empty() && !name.contains(['=', '\0']),
                        "invalid watched environment name"
                    );
                    match std::env::var_os(name) {
                        Some(value) => {
                            identity.update(&[1]);
                            let bytes = value.as_encoded_bytes();
                            identity.update(&(bytes.len() as u64).to_le_bytes());
                            identity.update(bytes);
                        }
                        None => {
                            identity.update(&[0]);
                        }
                    }
                }
                let identity = identity.finalize().to_hex().to_string();
                if !options.refresh
                    && let Some(entry) = store.get(&key)
                    && entry.spec == identity
                    && entry.inputs == inputs
                {
                    return Ok(entry.stdout.clone());
                }
                let stdout = spec.execute(root, &environment, shell.as_ref(), Some(&executable))?;
                store.insert(
                    key.clone(),
                    Entry {
                        spec: identity,
                        inputs,
                        stdout: stdout.clone(),
                    },
                );
                changed = true;
                Ok(stdout)
            };
            let value = resolve_one()
                .with_context(|| format!("command {key:?} in {}", origin.display()))?;
            Ok((key, value))
        })
        .collect();
    if changed {
        crate::render::write(&store_path, &serde_json::to_vec(&store)?)?;
    }
    values
}

impl Spec {
    fn execute(
        &self,
        root: &Path,
        environment: &Environment,
        shell: Option<&Invocation>,
        executable: Option<&Path>,
    ) -> Result<String> {
        let mut command = match &self.run {
            Run::Shell(script) => {
                ensure!(
                    !script.trim().is_empty(),
                    "run must contain a shell command"
                );
                shell.context("no shell selected for run")?.command(
                    environment,
                    root,
                    script,
                    executable,
                )
            }
            Run::Argv(arguments) => {
                let (program, args) = arguments
                    .split_first()
                    .context("run must include an executable")?;
                ensure!(!program.is_empty(), "run executable must not be empty");
                let mut command =
                    environment.command(root, executable.unwrap_or_else(|| Path::new(program)));
                command.args(args);
                command
            }
        };
        let output = command.output().context("starting subprocess")?;
        if !output.status.success() {
            let diagnostic = String::from_utf8_lossy(&output.stderr);
            let diagnostic = diagnostic.trim_end();
            if diagnostic.is_empty() {
                bail!("subprocess failed with {}", output.status);
            }
            bail!("subprocess failed with {}: {diagnostic}", output.status);
        }
        let mut text =
            String::from_utf8(output.stdout).context("subprocess stdout must be UTF-8")?;
        if self.trim {
            text.truncate(text.trim_end_matches(['\r', '\n']).len());
        }
        Ok(text)
    }
}
