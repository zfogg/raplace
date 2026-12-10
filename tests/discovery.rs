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
        "inner inside x"
    );
    assert!(!cwd.join("result").exists());
    assert!(!outer.join("result").exists());

    let sibling = outer.join("other/deep");
    fs::create_dir_all(&sibling).unwrap();
    write(&outer, "template/outer.j2", "outer mapping: {{ fragment }}");
    assert_status(render(&sibling, &home, &[]), None);
    assert_eq!(
        fs::read_to_string(outer.join("outer")).unwrap(),
        "outer mapping: x"
    );
}

#[test]
fn external_config_requires_values_and_ignores_project_markers() {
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
        render(&cwd, &home, &["--config-types=system,user"]),
        Some("needs at least one template variable"),
    );
    write(&cwd, "override.env", "global='cli only'\n");
    assert_status(
        render(
            &cwd,
            &home,
            &["--config-types=system,user", "--env", "override.env"],
        ),
        Some("needs at least one template variable"),
    );
    write(
        &home,
        ".config/raplace/config.d/settings.toml",
        "[value]\nglobal = 'from fragment'\n",
    );
    write(&cwd, "raplace.toml", "invalid TOML contents [");
    assert_status(render(&cwd, &home, &["--config-types=system,user"]), None);
    assert_eq!(
        fs::read_to_string(cwd.join("result")).unwrap(),
        "from fragment"
    );
    assert_status(
        render(
            &cwd,
            &home,
            &[
                "--config-types=system,user",
                "--config-file",
                "raplace.toml",
            ],
        ),
        Some("require project in --config-types"),
    );
}

#[cfg(windows)]
#[test]
fn windows_cli_merges_program_data_before_roaming_and_project() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let home = temp.path().join("home");
    write(
        &project,
        "raplace.toml",
        "[value]\nproject = 'local'\nselected = 'local'\n",
    );
    write(
        &project,
        "template/result.j2",
        "{{ project }} {{ user }} {{ selected }}",
    );
    write(
        &home,
        "appdata/raplace/config.toml",
        "[value]\nuser = 'roaming'\nselected = 'roaming'\n",
    );
    write(
        &home,
        "system/raplace/config.toml",
        "[value]\nselected = 'system'\n",
    );
    write(
        &home,
        "system/raplace/config.d/override.toml",
        "[value]\nselected = 'system fragment'\n",
    );
    assert_status(render(&project, &home, &[]), None);
    assert_eq!(
        fs::read_to_string(project.join("result")).unwrap(),
        "local roaming local"
    );
}

#[test]
fn parent_layers_are_opt_in_and_merge_farthest_first() {
    let temp = tempfile::tempdir().unwrap();
    let outer = temp.path().join("outer");
    let near = outer.join("near");
    let project = near.join("project");
    let cwd = project.join("src/deep");
    let home = temp.path().join("home");
    write(
        &outer,
        "raplace.toml",
        "[value]\nchoice='outer'\nouter='loaded'\n",
    );
    write(&near, ".raplace/config.toml", "[value]\nchoice='near'\n");
    write(
        &near,
        ".raplace/config.d/more.toml",
        "[value]\nfragment='yes'\n",
    );
    write(&project, "raplace.toml", "[value]\nchoice='project'\n");
    write(
        &home,
        ".config/raplace/config.toml",
        "[value]\nchoice='user'\nuser='yes'\n",
    );
    let template = "{{ choice }} {{ outer | default('-') }} {{ fragment | default('-') }} {{ user | default('-') }}";
    write(&project, "template/result.j2", template);
    write(&cwd, "template/result.j2", template);

    for (args, dir, expected) in [
        (&[][..], &project, "project - - yes"),
        (
            &["--config-types=project,parent,user"][..],
            &project,
            "project loaded yes yes",
        ),
        (
            &["--config-types=parent,user"][..],
            &cwd,
            "project loaded yes yes",
        ),
        (&["--config-types=parent"][..], &cwd, "project loaded yes -"),
        (&["--config-types=project"][..], &project, "project - - -"),
        (&["--config-types=user"][..], &cwd, "user - - yes"),
    ] {
        assert_status(render(&cwd, &home, args), None);
        assert_eq!(fs::read_to_string(dir.join("result")).unwrap(), expected);
    }

    let without_project = near.join("other");
    write(&without_project, "template/result.j2", template);
    assert_status(
        render(&without_project, &home, &["--config-types=user,parent"]),
        None,
    );
    assert_eq!(
        fs::read_to_string(without_project.join("result")).unwrap(),
        "near loaded yes yes"
    );
    assert_status(
        render(
            &cwd,
            &home,
            &["--config-types=parent", "--config-dir", ".raplace"],
        ),
        Some("require project in --config-types"),
    );
}
