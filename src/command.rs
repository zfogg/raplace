use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
};

mod watch;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    run: Run,
    #[serde(default)]
    cache: bool,
    #[serde(default)]
    watch: Vec<String>,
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

pub fn resolve(
    commands: BTreeMap<String, Spec>,
    origins: &BTreeMap<String, PathBuf>,
    root: &Path,
    cache: &Path,
) -> Result<BTreeMap<String, String>> {
    let store_path = cache.join("commands.json");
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
    let values = commands
        .into_iter()
        .map(|(key, spec)| {
            let origin = &origins[&key];
            let mut resolve_one = || -> Result<String> {
                if !spec.cache {
                    return spec.execute(root);
                }
                let base = origin
                    .parent()
                    .context("configuration path has no parent directory")?;
                let inputs = watch::snapshot(base, &spec.watch, cache)?;
                let mut identity = blake3::Hasher::new();
                identity.update(b"Raplace command cache v1\0");
                for path in [root, origin] {
                    let bytes = path.as_os_str().as_encoded_bytes();
                    identity.update(&(bytes.len() as u64).to_le_bytes());
                    identity.update(bytes);
                }
                identity.update(&serde_json::to_vec(&spec)?);
                let identity = identity.finalize().to_hex().to_string();
                if let Some(entry) = store.get(&key)
                    && entry.spec == identity
                    && entry.inputs == inputs
                {
                    return Ok(entry.stdout.clone());
                }
                let stdout = spec.execute(root)?;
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
    fn execute(&self, root: &Path) -> Result<String> {
        let mut command = match &self.run {
            Run::Shell(script) => {
                ensure!(
                    !script.trim().is_empty(),
                    "run must contain a shell command"
                );
                shell(script)
            }
            Run::Argv(arguments) => {
                let (program, args) = arguments
                    .split_first()
                    .context("run must include an executable")?;
                ensure!(!program.is_empty(), "run executable must not be empty");
                // Resolve explicit relative executable paths against the same project root as the child.
                let path = Path::new(program);
                let mut command = if path.is_relative() && path.components().count() > 1 {
                    Command::new(root.join(path))
                } else {
                    Command::new(program)
                };
                command.args(args);
                command
            }
        };
        let output = command
            .current_dir(root)
            .output()
            .context("starting subprocess")?;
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

#[cfg(not(windows))]
fn shell(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}

#[cfg(windows)]
fn shell(script: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new("cmd.exe");
    // /s strips the surrounding quotes. Keep the command's internal quoting verbatim.
    command
        .args(["/d", "/s", "/c"])
        .raw_arg(format!("\"{script}\""));
    command
}
