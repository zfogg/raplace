use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn render(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_raplace"))
        .current_dir(cwd)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("appdata"))
        .env("PROGRAMDATA", home.join("system"))
        .env("XDG_CONFIG_HOME", home.join("xdg-user"))
        .env("XDG_CONFIG_DIRS", home.join("xdg-system"))
        .args(["render", "--jobs", "2"])
        .args(args)
        .output()
        .unwrap()
}

fn assert_status(result: Output, expected_error: Option<&str>) {
    let error = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.success(), expected_error.is_none(), "{error}");
    if let Some(expected) = expected_error {
        assert!(error.contains(expected), "{error}");
    }
}

fn write(root: &Path, name: &str, contents: &str) {
    let target = root.join(name);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, contents).unwrap();
}

#[test]
fn searches_ancestors_and_resolves_paths_from_the_nearest_project() {
    let temp = tempfile::tempdir().unwrap();
    let outer = temp.path().join("outer");
    let project = outer.join("inner");
    let cwd = project.join("src/module/deep");
    fs::create_dir_all(&cwd).unwrap();
    write(&outer, "raplace.toml", "[value]\nname = 'outer'\n");
    write(
        &project,
        ".raplace/config.toml",
        "[value]\nname = 'inner'\n[import]\ntext = 'data/value.txt'\n",
    );
    write(&project, "data/value.txt", "inside");
    write(
        &project,
        "template/result.j2",
        "{{ name }} {{ text }} {{ fragment }}",
    );
    let home = temp.path().join("home");
    write(
        &home,
        ".config/raplace/config.toml",
        "[value]\nname = 'user'\n",
    );
    write(
        &home,
        ".config/raplace/config.d/x.toml",
        "[value]\nfragment = 'x'\n",
    );
    write(
        &home,
        ".config/raplace/config.d/a.toml",
        "[value]\nfragment = 'a'\n",
    );
    write(
        &home,
        ".config/raplace/config.d/z.toml",
        "[value]\nfragment = 'z'\n",
    );
    assert_status(render(&cwd, &home, &[]), None);
    assert_eq!(
        fs::read_to_string(project.join("result")).unwrap(),
        "user inside x"
    );
    assert!(!cwd.join("result").exists());
    assert!(!outer.join("result").exists());
}

#[test]
fn no_project_requires_config_and_values_and_ignores_project_markers() {
    let temp = tempfile::tempdir().unwrap();
    let cwd = temp.path().join("elsewhere");
    let home = temp.path().join("home");
    write(&cwd, "template/result.j2", "{{ global }}");
    write(
        &home,
        ".config/raplace/config.d/settings.toml",
        "env = []\n",
    );
    assert_status(render(&cwd, &home, &[]), Some("no project config found"));
    assert_status(
        render(&cwd, &home, &["--no-project"]),
        Some("needs at least one template variable"),
    );
    write(
        &home,
        ".config/raplace/config.d/settings.toml",
        "[value]\nglobal = 'from fragment'\n",
    );
    write(&cwd, "raplace.toml", "invalid TOML contents [");
    assert_status(render(&cwd, &home, &["--no-project"]), None);
    assert_eq!(
        fs::read_to_string(cwd.join("result")).unwrap(),
        "from fragment"
    );
    assert_status(
        render(
            &cwd,
            &home,
            &["--no-project", "--config-file", "raplace.toml"],
        ),
        Some("cannot be used with"),
    );
}
