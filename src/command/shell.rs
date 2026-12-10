use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Shell {
    Program(PathBuf),
    Options(Options),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    program: PathBuf,
    args: Option<Vec<String>>,
}

pub struct Invocation {
    program: PathBuf,
    args: Vec<String>,
}

#[derive(Default)]
pub struct Environment {
    project_only: bool,
    #[cfg(unix)]
    account: std::cell::OnceCell<Option<PathBuf>>,
    #[cfg(unix)]
    path: std::cell::OnceCell<Option<std::ffi::OsString>>,
}

impl Environment {
    pub fn new(project_only: bool) -> Self {
        Self {
            project_only,
            #[cfg(unix)]
            account: std::cell::OnceCell::new(),
            #[cfg(unix)]
            path: std::cell::OnceCell::new(),
        }
    }

    pub fn select(&self, configured: Option<&Shell>) -> Result<Invocation> {
        let (program, args) = match configured {
            Some(Shell::Program(program)) => (program.clone(), None),
            Some(Shell::Options(options)) => (options.program.clone(), options.args.clone()),
            None if self.project_only => (
                if cfg!(windows) {
                    PathBuf::from("cmd.exe")
                } else {
                    PathBuf::from("/bin/sh")
                },
                None,
            ),
            None => (
                variable("SHELL").unwrap_or_else(|| self.platform_shell()),
                None,
            ),
        };
        ensure!(
            !program.as_os_str().is_empty(),
            "shell executable must not be empty"
        );
        let args = args.unwrap_or_else(|| {
            let flags: &[&str] = if cfg!(windows) && stem_is(&program, "cmd") {
                &["/d", "/s", "/c"]
            } else if stem_is(&program, "pwsh") || stem_is(&program, "powershell") {
                &["-NoProfile", "-Command"]
            } else {
                &["-c"]
            };
            flags.iter().map(|flag| (*flag).to_owned()).collect()
        });
        Ok(Invocation { program, args })
    }

    pub fn resolve(&self, root: &Path, program: &Path) -> Result<PathBuf> {
        let candidates = if program.is_absolute() || program.components().count() > 1 {
            vec![root.join(program)]
        } else {
            let command = self.command(root, program);
            let path = command
                .get_envs()
                .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
                .and_then(|(_, value)| value.map(ToOwned::to_owned))
                .or_else(|| env::var_os("PATH"))
                .unwrap_or_default();
            let mut directories = Vec::new();
            #[cfg(windows)]
            {
                if let Ok(exe) = env::current_exe()
                    && let Some(parent) = exe.parent()
                {
                    directories.push(parent.to_owned());
                }
                directories.push(root.to_owned());
                if let Some(windows) = env::var_os("SystemRoot").map(PathBuf::from) {
                    directories.push(windows.join("System32"));
                    directories.push(windows);
                }
            }
            directories.extend(env::split_paths(&path));
            directories
                .into_iter()
                .map(|dir| root.join(dir).join(program))
                .collect()
        };
        for candidate in candidates {
            #[cfg(windows)]
            let candidate = if program.extension().is_none() {
                candidate.with_extension("exe")
            } else {
                candidate
            };
            if candidate.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if candidate.metadata()?.permissions().mode() & 0o111 == 0 {
                        continue;
                    }
                }
                return Ok(candidate.canonicalize()?);
            }
        }
        None.with_context(|| format!("locating executable {}", program.display()))
    }

    pub fn command(&self, root: &Path, program: &Path) -> Command {
        // Explicit relative paths use the same root as the script's working directory.
        let mut command = if program.is_relative() && program.components().count() > 1 {
            Command::new(root.join(program))
        } else {
            Command::new(program)
        };
        command.current_dir(root);
        #[cfg(unix)]
        if !self.project_only
            && let Some(path) = self.path.get_or_init(|| {
                self.account_shell()
                    .and_then(login_path)
                    .or_else(|| env::var_os("PATH"))
            })
        {
            command.env("PATH", path);
        }
        command
    }

    #[cfg(unix)]
    fn account_shell(&self) -> Option<&Path> {
        self.account.get_or_init(account_shell).as_deref()
    }

    #[cfg(unix)]
    fn platform_shell(&self) -> PathBuf {
        self.account_shell()
            .unwrap_or(Path::new("/bin/sh"))
            .to_owned()
    }

    #[cfg(windows)]
    fn platform_shell(&self) -> PathBuf {
        variable("COMSPEC").unwrap_or_else(|| PathBuf::from("cmd.exe"))
    }

    #[cfg(not(any(unix, windows)))]
    fn platform_shell(&self) -> PathBuf {
        PathBuf::from("sh")
    }
}

impl Invocation {
    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn command(
        &self,
        environment: &Environment,
        root: &Path,
        script: &str,
        executable: Option<&Path>,
    ) -> Command {
        let mut command = environment.command(root, executable.unwrap_or(&self.program));
        command.args(&self.args);
        #[cfg(windows)]
        if stem_is(&self.program, "cmd") {
            use std::os::windows::process::CommandExt;
            // /s removes this outer quote pair and preserves the script's own quoting.
            command.raw_arg(format!("\"{script}\""));
            return command;
        }
        command.arg(script);
        command
    }

    pub fn hash(&self, hash: &mut blake3::Hasher) -> Result<()> {
        let program = self.program.as_os_str().as_encoded_bytes();
        hash.update(&(program.len() as u64).to_le_bytes());
        hash.update(program);
        hash.update(&serde_json::to_vec(&self.args)?);
        Ok(())
    }
}

fn variable(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn stem_is(program: &Path, name: &str) -> bool {
    program
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
}

#[cfg(unix)]
fn account_shell() -> Option<PathBuf> {
    use std::{
        ffi::{CStr, OsStr},
        mem::MaybeUninit,
        os::unix::ffi::OsStrExt,
        ptr,
    };

    let mut buffer = vec![0; 4096];
    loop {
        let mut entry = MaybeUninit::<libc::passwd>::uninit();
        let mut result = ptr::null_mut();
        // SAFETY: All output pointers refer to writable storage. Any passwd
        // strings returned by getpwuid_r are used before its buffer is dropped.
        let status = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                entry.as_mut_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE {
            buffer.resize(buffer.len().checked_mul(2)?, 0);
            continue;
        }
        if status != 0 || result.is_null() {
            return None;
        }
        // SAFETY: A successful lookup with a non-null result initialized entry.
        let shell = unsafe { entry.assume_init().pw_shell };
        if shell.is_null() {
            return None;
        }
        // SAFETY: pw_shell is a NUL-terminated string in the lookup buffer.
        let shell = Path::new(OsStr::from_bytes(
            unsafe { CStr::from_ptr(shell) }.to_bytes(),
        ));
        return shell.is_absolute().then(|| shell.to_owned());
    }
}

#[cfg(unix)]
fn login_path(shell: &Path) -> Option<std::ffi::OsString> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    // Read the exported PATH via sh so shells with list-valued variables (fish)
    // work too. The framing distinguishes it from messages in login profiles.
    const SCRIPT: &str = r#"/bin/sh -c 'printf "\000raplace-login-path\000%s\000" "$PATH"'"#;
    const MARKER: &[u8] = b"\0raplace-login-path\0";
    let mut command = Command::new(shell);
    if let Some(home) = env::home_dir().filter(|path| path.is_dir()) {
        command.current_dir(home);
    }
    let output = command.args(["-l", "-c", SCRIPT]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let start = output
        .stdout
        .windows(MARKER.len())
        .rposition(|bytes| bytes == MARKER)?
        + MARKER.len();
    let path = &output.stdout[start..];
    let end = path.iter().position(|byte| *byte == 0)?;
    Some(OsString::from_vec(path[..end].to_vec()))
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn executable(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn selects_a_shell_on_the_account_login_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let bin = root.join("profile bin");
        fs::create_dir(&bin).unwrap();
        let account = root.join("account-shell");
        executable(
            &account,
            &format!(
                "#!/bin/sh\n[ \"$1\" = '-l' ] || exit 9\nprintf 'profile noise\\n'\nexport PATH='{}'\nshift\nexec /bin/sh \"$@\"\n",
                bin.display().to_string().replace('\'', "'\\''")
            ),
        );
        executable(
            &bin.join("another-shell"),
            "#!/bin/sh\n[ \"$1\" = '-script' ] || exit 9\nshift\nexec /bin/sh -c \"$1\"\n",
        );
        executable(
            &bin.join("only-in-profile"),
            "#!/bin/sh\nprintf 'found via profile'\n",
        );
        let environment = Environment::default();
        environment.account.set(Some(account)).unwrap();
        let chosen = Shell::Options(Options {
            program: "another-shell".into(),
            args: Some(vec!["-script".into()]),
        });
        let result = environment
            .select(Some(&chosen))
            .unwrap()
            .command(&environment, root, "only-in-profile", None)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"found via profile");
        assert_eq!(
            environment.path.get().unwrap().as_deref(),
            Some(bin.as_os_str())
        );
    }
}
