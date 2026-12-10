use std::{
    fs,
    path::Path,
    process::{Command, Output},
    time::{Duration, SystemTime},
};

fn write(root: &Path, path: &str, contents: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn render(root: &Path, extra: &[&str]) -> Output {
    cli(root).args(extra).output().unwrap()
}

fn cli(root: &Path) -> Command {
    let isolated = root.join("isolated-home");
    let mut command = Command::new(env!("CARGO_BIN_EXE_raplace"));
    command
        .current_dir(root)
        .env_remove("SHELL")
        .env_remove("RAPLACE_CACHE_FILE")
        .env("RAPLACE_CACHE_DIR", "build/raplace")
        .env("HOME", &isolated)
        .env("USERPROFILE", &isolated)
        .env("APPDATA", &isolated)
        .env("PROGRAMDATA", &isolated)
        .env("XDG_CONFIG_HOME", &isolated)
        .env("XDG_CONFIG_DIRS", &isolated)
        .args(["render", "--jobs", "2"]);
    command
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn invocations(root: &Path) -> usize {
    fs::read_to_string(root.join("invocations"))
        .unwrap()
        .lines()
        .count()
}

fn store(root: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(root.join("build/raplace/commands.json")).unwrap()).unwrap()
}

fn watch_invalidates_shell_command(script: &str, expected_stdout: &str) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, ".raplace/config.toml", "env = []\n");
    write(
        root,
        ".raplace/command.toml",
        &format!(
            r#"
[command]
result = {{ run = {}, cache = true, watch = ["../src/*.txt", "../**/*.json", "!../**/tmp.json"] }}
"#,
            toml::Value::String(script.to_owned())
        ),
    );
    write(root, "template/result.j2", "{{ result }}");
    write(root, "src/watched.txt", "unchanged bytes");
    write(root, "src/nested/ignored.txt", "irrelevant");
    write(root, "data/tmp.json", "{}");

    success(render(root, &[]));
    let first = store(root);
    assert_eq!(invocations(root), 1);
    assert_eq!(
        first["result"]["inputs"]["timestamps"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let text = fs::read_to_string(root.join("result")).unwrap();
    assert!(text.contains(expected_stdout), "{text}");
    assert!(text.ends_with('\n'));

    write(root, "src/nested/ignored.txt", "new bytes in subdirectory");
    write(root, "data/tmp.json", "{\"ignored\":true}");
    success(render(root, &[]));
    assert_eq!(invocations(root), 1);
    assert_eq!(store(root), first);

    let watched = root.join("src/watched.txt");
    let before_touch = fs::read(&watched).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&watched)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    assert_eq!(fs::read(&watched).unwrap(), before_touch);
    success(render(root, &[]));
    assert_eq!(invocations(root), 2);
    let touched = store(root);
    assert_eq!(
        touched["result"]["inputs"]["membership"],
        first["result"]["inputs"]["membership"]
    );
    assert_ne!(
        touched["result"]["inputs"]["timestamps"],
        first["result"]["inputs"]["timestamps"]
    );
    success(render(root, &[]));
    assert_eq!(invocations(root), 2);
    assert_eq!(store(root), touched);

    fs::rename(&watched, root.join("src/renamed.txt")).unwrap();
    success(render(root, &[]));
    assert_eq!(invocations(root), 3);
    assert_ne!(
        store(root)["result"]["inputs"]["membership"],
        touched["result"]["inputs"]["membership"]
    );
    write(root, "data/live.json", "{}");
    success(render(root, &[]));
    assert_eq!(invocations(root), 4);
    fs::remove_file(root.join("data/live.json")).unwrap();
    success(render(root, &[]));
    assert_eq!(invocations(root), 5);
    success(render(root, &[]));
    assert_eq!(invocations(root), 5);
}

#[cfg(unix)]
#[test]
fn posix_ls_is_cached_until_watched_paths_change() {
    watch_invalidates_shell_command("printf 'run\\n' >> invocations && ls -l src", "watched.txt");
}

#[cfg(windows)]
#[test]
fn windows_dir_is_cached_until_watched_paths_change() {
    watch_invalidates_shell_command("echo run>>invocations & dir /b src", "watched.txt");
}

#[test]
fn cache_without_watches_reuses_stdout_and_rejects_failures() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "template/result.j2", "{{ result }}");
    let script = if cfg!(windows) {
        "echo run>>invocations & echo result"
    } else {
        "printf 'run\\n' >> invocations && printf 'result\\n'"
    };
    let config = |run: &str, cache| {
        format!(
            "[command]\nresult = {{ run = {}, cache = {cache}, trim = true }}\n",
            toml::Value::String(run.to_owned())
        )
    };
    write(root, "raplace.toml", &config(script, true));
    success(render(root, &[]));
    assert_eq!(fs::read_to_string(root.join("result")).unwrap(), "result");
    success(render(root, &[]));
    assert_eq!(invocations(root), 1);
    let entry = store(root);
    assert!(
        entry["result"]["inputs"]["timestamps"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    write(root, "raplace.toml", &config("exit 7", true));
    let failure = render(root, &[]);
    assert!(!failure.status.success());
    let diagnostic = String::from_utf8_lossy(&failure.stderr);
    assert!(diagnostic.contains("command \"result\""), "{diagnostic}");
    assert!(
        diagnostic.contains("exit status: 7") || diagnostic.contains("exit code: 7"),
        "{diagnostic}"
    );
    assert_eq!(store(root), entry);

    write(root, "raplace.toml", &config(script, false));
    success(render(root, &[]));
    success(render(root, &[]));
    assert_eq!(invocations(root), 3);
}

#[test]
fn command_override_uses_its_own_watch_base_and_build_cache() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "template/result.j2", "{{ result }}");
    write(
        root,
        "raplace.toml",
        "[command]\nresult = { run = 'exit 9' }\n",
    );
    let script = if cfg!(windows) {
        "echo run>>invocations & echo replacement"
    } else {
        "printf 'run\\n' >> invocations && printf 'replacement\\n'"
    };
    write(
        root,
        "fragments/override.toml",
        &format!(
            r#"
[command]
result = {{ run = {}, trim = true, cache = true, watch = ["/dir/*.txt", "**/*.json", "!tmp.json"] }}
"#,
            toml::Value::String(script.to_owned())
        ),
    );
    write(root, "dir/outside.txt", "outside");
    write(root, "fragments/dir/watched.txt", "inside");
    write(root, "fragments/dir/tmp.json", "{}");
    let args = ["--config-file", "raplace.toml", "--config-dir", "fragments"];
    success(render(root, &args));
    assert_eq!(
        fs::read_to_string(root.join("result")).unwrap(),
        "replacement"
    );
    write(root, "dir/outside.txt", "still outside");
    write(root, "fragments/dir/tmp.json", "{\"excluded\":true}");
    success(render(root, &args));
    assert_eq!(invocations(root), 1);
    write(root, "fragments/dir/watched.txt", "new contents inside");
    success(render(root, &args));
    assert_eq!(invocations(root), 2);

    let alternate = [args.as_slice(), &["--cache-dir", "build/alternate"]].concat();
    success(render(root, &alternate));
    success(render(root, &alternate));
    assert_eq!(invocations(root), 3);
    assert!(root.join("build/alternate/commands.json").is_file());
}

#[test]
fn build_files_are_watchable_beside_the_cache() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "template/result.j2", "{{ result }}");
    let script = if cfg!(windows) {
        "echo run>>invocations & echo built"
    } else {
        "printf 'run\\n' >> invocations && echo built"
    };
    write(
        root,
        "raplace.toml",
        &format!(
            r#"
[command]
result = {{ run = {}, cache = true, watch = ["/build/"] }}
"#,
            toml::Value::String(script.to_owned())
        ),
    );
    write(
        root,
        "build/CMakeCache.txt",
        "CMAKE_MAKE_PROGRAM:FILEPATH=ninja\n",
    );
    let args = ["--cache-dir", "build"];
    success(render(root, &args));
    success(render(root, &args));
    assert_eq!(invocations(root), 1);
    write(
        root,
        "build/CMakeCache.txt",
        "CMAKE_MAKE_PROGRAM:FILEPATH=ninja-new\n",
    );
    success(render(root, &args));
    success(render(root, &args));
    assert_eq!(invocations(root), 2);
}

#[test]
fn a_failed_command_does_not_discard_another_commands_successful_cache_entry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let script = if cfg!(windows) {
        "echo run>>invocations & echo ok"
    } else {
        "printf 'run\\n' >> invocations && echo ok"
    };
    let first = format!(
        "[command]\na_first = {{ run = {}, cache = true }}\n",
        toml::Value::String(script.to_owned())
    );
    write(
        root,
        "raplace.toml",
        &format!("{first}z_fails = {{ run = 'exit 8', cache = true }}\n"),
    );
    for _ in 0..2 {
        let failed = render(root, &[]);
        assert!(!failed.status.success());
        assert!(String::from_utf8_lossy(&failed.stderr).contains("z_fails"));
        assert_eq!(invocations(root), 1);
        assert!(store(root).get("z_fails").is_none());
    }
    write(root, "raplace.toml", &first);
    success(render(root, &[]));
    assert_eq!(invocations(root), 1);
}

#[test]
fn argv_git_describe_writes_version_and_dirty_suffix() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    success(git(&["init", "-q"]));
    success(git(&["config", "user.email", "raplace@example.invalid"]));
    success(git(&["config", "user.name", "Raplace Test"]));
    write(root, "src/key.txt", "one\n");
    success(git(&["add", "src/key.txt"]));
    success(git(&["commit", "-q", "--no-gpg-sign", "-m", "first"]));
    success(git(&["-c", "tag.gpgSign=false", "tag", "v1.2.3"]));
    write(root, "src/key.txt", "two\n");
    success(git(&["commit", "-q", "--no-gpg-sign", "-am", "second"]));
    write(root, "template/version.j2", "{{ version }}");
    write(
        root,
        "raplace.toml",
        r#"
[command]
version = { run = ["git", "describe", "--tags", "--long", "--dirty", "--always", "--match", "v[0-9]*"], trim = true }
"#,
    );
    success(render(root, &[]));
    let version = fs::read_to_string(root.join("version")).unwrap();
    let expected = git(&[
        "describe", "--tags", "--long", "--dirty", "--always", "--match", "v[0-9]*",
    ]);
    assert_eq!(
        version,
        String::from_utf8_lossy(&expected.stdout).trim_end()
    );
    assert!(version.starts_with("v1.2.3-1-g"), "{version}");
    write(root, "src/key.txt", "three\n");
    success(render(root, &[]));
    assert_eq!(
        fs::read_to_string(root.join("version")).unwrap(),
        format!("{version}-dirty")
    );
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn layered_shells_replace_defaults_but_per_command_shell_wins() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project_shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    let (project_script, override_shell, override_script) = if cfg!(windows) {
        (
            "echo project",
            "powershell.exe",
            "Write-Output 'local override'",
        )
    } else {
        ("echo project", "./override-shell", "echo override body")
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        write(
            root,
            "override-shell",
            "#!/bin/sh\nprintf 'local override:'\nexec /bin/sh \"$@\"\n",
        );
        fs::set_permissions(
            root.join("override-shell"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    write(root, "template/result.j2", "{{ version }}|{{ special }}");
    write(
        root,
        "raplace.toml",
        &format!(
            r#"
shell = {{ program = "{project_shell}" }}
[command]
version = {{ run = "{project_script}", trim = true }}
special = {{ run = "{override_script}", shell = "{override_shell}", trim = true }}
"#
        ),
    );
    let home = root.join("isolated-home");
    write(
        &home,
        ".config/raplace/config.toml",
        "shell = { program = 'no-such-user-shell', args = ['--wrong-user-flags'] }\n",
    );
    let system_shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    write(
        &home,
        "raplace/config.toml",
        &format!("shell = {{ program = '{system_shell}' }}\n"),
    );

    success(
        cli(root)
            .env("SHELL", "no-such-environment-shell")
            .output()
            .unwrap(),
    );
    let overridden = if cfg!(windows) {
        "local override"
    } else {
        "local override:override body"
    };
    assert_eq!(
        fs::read_to_string(root.join("result")).unwrap(),
        format!("project|{overridden}")
    );
}

#[test]
fn shell_environment_selects_the_default_and_invalidates_cached_stdout() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "template/result.j2", "{{ result }}");
    write(
        root,
        "raplace.toml",
        "[command]\nresult = { run = 'echo output', cache = true, trim = true }\n",
    );
    #[cfg(unix)]
    let selected = {
        use std::os::unix::fs::PermissionsExt;
        write(
            root,
            "alternate shell",
            "#!/bin/sh\nprintf 'selected:'\nexec /bin/sh \"$@\"\n",
        );
        let path = root.join("alternate shell");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    #[cfg(windows)]
    let selected = std::path::PathBuf::from("powershell.exe");

    success(cli(root).env("SHELL", &selected).output().unwrap());
    let initial = store(root);
    #[cfg(unix)]
    assert_eq!(
        fs::read_to_string(root.join("result")).unwrap(),
        "selected:output"
    );
    let replacement = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    success(cli(root).env("SHELL", replacement).output().unwrap());
    assert_ne!(store(root)["result"]["spec"], initial["result"]["spec"]);
    assert_eq!(fs::read_to_string(root.join("result")).unwrap(), "output");
}

#[test]
fn argv_rejects_a_per_command_shell() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(
        root,
        "raplace.toml",
        "[command]\nversion = { run = ['git', '--version'], shell = 'bash' }\n",
    );
    let failed = render(root, &[]);
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("shell only applies when run is a string")
    );
}

#[test]
fn watched_environment_and_manual_refresh() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let script = if cfg!(windows) {
        "echo %RAPLACE_TEST_VALUE%"
    } else {
        "printf %s \"$RAPLACE_TEST_VALUE\""
    };
    write(
        root,
        "raplace.toml",
        &format!(
            "[command]\nvalue = {{ run = {}, cache = true, trim = true, watch_env = [\"RAPLACE_TEST_VALUE\"] }}\n",
            serde_json::to_string(script).unwrap()
        ),
    );
    write(root, "template/value.j2", "{{ value }}");
    let render = |value: &str, opts: &[&str]| {
        success(
            cli(root)
                .env("RAPLACE_TEST_VALUE", value)
                .args(opts)
                .output()
                .unwrap(),
        );
    };
    render("first", &[]);
    assert_eq!(fs::read_to_string(root.join("value")).unwrap(), "first");
    render("second", &[]);
    assert_eq!(fs::read_to_string(root.join("value")).unwrap(), "second");
    let index = root.join("build/raplace/commands.json");
    let marker = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(marker)
        .unwrap();
    render("second", &[]);
    assert_eq!(fs::metadata(&index).unwrap().modified().unwrap(), marker);
    render("second", &["--refresh-commands"]);
    assert_ne!(fs::metadata(&index).unwrap().modified().unwrap(), marker);
}

fn command_selection_fixture(root: &Path, names: &[&str]) {
    let mut config = String::from("[command]\n");
    for name in names {
        let value = format!("RAPLACE_TEST_{name}");
        let script = if cfg!(windows) {
            format!("echo {name}>>trace & echo %{value}%")
        } else {
            format!("echo {name} >> trace; printf '%s' \"${value}\"")
        };
        config.push_str(&format!(
            "{name} = {{ run = {}, cache = true, trim = true, watch_env = [\"{value}\"] }}\n",
            serde_json::to_string(&script).unwrap()
        ));
        write(
            root,
            &format!("template/{name}.j2"),
            &format!("{{{{ {name} }}}}"),
        );
    }
    write(root, "raplace.toml", &config);
}

fn selected_run(root: &Path, args: &[&str], values: [&str; 3]) -> Output {
    cli(root)
        .env("RAPLACE_TEST_alpha", values[0])
        .env("RAPLACE_TEST_beta", values[1])
        .env("RAPLACE_TEST_gamma", values[2])
        .args(args)
        .output()
        .unwrap()
}

fn saved_values(root: &Path) -> [String; 3] {
    ["alpha", "beta", "gamma"].map(|name| fs::read_to_string(root.join(name)).unwrap())
}

#[test]
fn cache_flags_refresh_and_reuse_only_the_selected_commands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    command_selection_fixture(root, &["alpha", "beta", "gamma"]);
    let mut count = 0;
    for (args, env, expected, invocations) in [
        (&[][..], ["a1", "b1", "g1"], ["a1", "b1", "g1"], 3),
        (&[][..], ["a1", "b1", "g1"], ["a1", "b1", "g1"], 0),
        (
            &["--refresh-commands", "alpha"][..],
            ["a1", "b1", "g1"],
            ["a1", "b1", "g1"],
            1,
        ),
        (
            &["--refresh-commands=alpha"][..],
            ["a1", "b2", "g1"],
            ["a1", "b2", "g1"],
            2,
        ),
        (
            &["--cached-commands=beta"][..],
            ["a2", "b3", "g1"],
            ["a2", "b2", "g1"],
            1,
        ),
        (
            &["--cached-commands=beta", "--refresh-commands=alpha"][..],
            ["a2", "b3", "g2"],
            ["a2", "b2", "g2"],
            2,
        ),
        (
            &["--refresh-commands=alpha,gamma", "--cached-commands=beta"][..],
            ["a3", "b3", "g3"],
            ["a3", "b2", "g3"],
            2,
        ),
        (
            &["--cached-commands"][..],
            ["a4", "b4", "g4"],
            ["a3", "b2", "g3"],
            0,
        ),
        (
            &["--refresh-commands"][..],
            ["a3", "b2", "g3"],
            ["a3", "b2", "g3"],
            3,
        ),
    ] {
        success(selected_run(root, args, env));
        assert_eq!(saved_values(root), expected, "{args:?}");
        count += invocations;
        assert_eq!(
            fs::read_to_string(root.join("trace"))
                .unwrap()
                .lines()
                .count(),
            count,
            "{args:?}"
        );
    }
}

#[test]
fn cache_flags_reject_invalid_requests_before_running_any_commands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    command_selection_fixture(root, &["alpha", "beta", "gamma"]);
    let original = ["a1", "b1", "g1"];
    for (args, expected) in [
        (&["--cached-commands"][..], "no saved result"),
        (
            &["--cached-commands=gamma"][..],
            "no saved result for command \"gamma\"",
        ),
        (
            &["--refresh-commands=alpha", "--cached-commands=gamma"][..],
            "no saved result for command \"gamma\"",
        ),
        (
            &["--refresh-commands=alpha,absent"][..],
            "unknown command \"absent\"",
        ),
        (
            &["--cached-commands=absent"][..],
            "unknown command \"absent\"",
        ),
        (
            &["--refresh-commands", "--cached-commands"][..],
            "applies to all",
        ),
        (
            &["--cached-commands", "--refresh-commands=alpha"][..],
            "applies to all",
        ),
        (
            &["--refresh-commands", "--cached-commands=beta"][..],
            "applies to all",
        ),
        (
            &[
                "--refresh-commands=alpha,beta",
                "--cached-commands=beta,gamma",
            ][..],
            "command \"beta\"",
        ),
    ] {
        let result = selected_run(root, args, original);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && stderr.contains(expected),
            "{args:?}: {stderr}"
        );
        assert!(!root.join("trace").exists(), "a command ran for {args:?}");
        assert!(
            !root.join("build/raplace/commands.json").exists(),
            "{args:?}"
        );
    }
}

#[test]
fn cached_only_skips_validation_and_execution_of_changed_commands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    command_selection_fixture(root, &["alpha", "beta", "gamma"]);
    success(selected_run(root, &[], ["a1", "b1", "g1"]));
    let original_cache = fs::read(root.join("build/raplace/commands.json")).unwrap();
    let old_trace = fs::read(root.join("trace")).unwrap();
    let path = root.join("raplace.toml");
    let config = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|line| {
            if line.starts_with("alpha =") {
                "alpha = { run = [\"raplace-test-executable-that-does-not-exist\"], cache = true }"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&path, config).unwrap();
    success(selected_run(
        root,
        &["--cached-commands"],
        ["different", "different", "different"],
    ));
    assert_eq!(saved_values(root), ["a1", "b1", "g1"]);
    assert_eq!(
        fs::read(root.join("build/raplace/commands.json")).unwrap(),
        original_cache
    );
    assert_eq!(fs::read(root.join("trace")).unwrap(), old_trace);
    let result = selected_run(root, &[], ["different", "different", "different"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("locating executable"));
}
