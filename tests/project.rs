use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const BIN: &str = env!("CARGO_BIN_EXE_raplace");

fn run(dir: &Path, program: &str, args: &[&str]) -> Output {
    Command::new(program)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn text(dir: &Path, path: &str) -> String {
    fs::read_to_string(dir.join(path)).unwrap()
}

#[test]
fn archive_layers_edits_additions_removals_and_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(
        dir,
        "raplace.toml",
        "[value]\nname='base'\n[import]\ncert='cert.pem'\n[data]\nentry='entry.json'\n",
    );
    write(dir, ".env", "name=committed\n");
    write(dir, ".env.local", "name=local\n");
    let cert = format!(
        "-----BEGIN PUBLIC KEY-----\r\n{}\r\n-----END PUBLIC KEY-----\n",
        "AB😀=/+".repeat(20000)
    );
    write(dir, "cert.pem", &cert);
    write(dir, "entry.json", "[1,2,3]");
    write(
        dir,
        "template/a.j2",
        "{% set x = entry[0] %}{% if x == 1 %}{{ name }}{% endif %}\n{% for n in entry %}{{ n }}{% endfor %}\n{{ cert }}",
    );
    write(dir, "template/b.j2", "unchanged");
    let render = || success(run(dir, BIN, &["render", "--cache-dir", "build/raplace"]));
    render();
    assert_eq!(text(dir, "a"), format!("local\n123\n{cert}"));
    let archive = || {
        fs::read_dir(dir.join("build/raplace"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|ext| ext == "tar"))
            .unwrap()
    };
    let first = archive();
    let size = fs::metadata(&first).unwrap().len();
    let modified = |path| fs::metadata(dir.join(path)).unwrap().modified().unwrap();
    let timestamp = modified("b");
    render();
    assert_eq!(fs::metadata(&first).unwrap().len(), size);
    write(dir, "template/a.j2", "{{ name }} updated");
    render();
    assert_eq!(archive(), first);
    assert_eq!(fs::metadata(&first).unwrap().len(), size + 1024);
    fs::remove_file(dir.join(".env.local")).unwrap();
    render();
    assert_eq!(text(dir, "a"), "committed updated");
    let long_path = format!("{}/{}.txt", "path".repeat(28), "part".repeat(38));
    write(dir, &format!("template/{long_path}.j2"), "{{ missing }}");
    assert!(
        !run(dir, BIN, &["render", "--cache-dir", "build/raplace"])
            .status
            .success()
    );
    assert!(!dir.join(&long_path).exists());
    write(dir, ".env.local", "missing=present");
    let mut children: Vec<_> = (0..4)
        .map(|_| {
            Command::new(BIN)
                .args(["render", "--jobs", "2", "--cache-dir", "build/raplace"])
                .current_dir(dir)
                .spawn()
                .unwrap()
        })
        .collect();
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(text(dir, &long_path), "present");
    fs::remove_file(dir.join("template/a.j2")).unwrap();
    render();
    assert!(!dir.join("a").exists());
    assert!(!first.exists());
    assert_eq!(modified("b"), timestamp);
    let file = fs::File::open(archive()).unwrap();
    assert_eq!(tar::Archive::new(file).entries().unwrap().count(), 2);
}

#[test]
fn cli_default_separates_linked_worktrees_and_outputs() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let project = base.join("primary");
    fs::create_dir(&project).unwrap();
    write(&project, "raplace.toml", "[value]\nlabel='primary'\n");
    write(&project, "template/hello.j2", "{{ label }}");
    success(run(&project, "git", &["init", "-q"]));
    success(run(&project, "git", &["add", "."]));
    success(run(
        &project,
        "git",
        &[
            "-c",
            "user.name=Raplace",
            "-c",
            "user.email=raplace@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "Fixture",
        ],
    ));
    success(run(
        &project,
        "git",
        &["worktree", "add", "-q", "--detach", "../linked"],
    ));
    let linked = base.join("linked");
    write(&linked, "raplace.toml", "[value]\nlabel='linked'\n");
    fs::create_dir(linked.join("nested")).unwrap();
    let render = |root: &Path, args: &[&str]| {
        let mut command = Command::new(BIN);
        command
            .current_dir(root)
            .env_remove("RAPLACE_CACHE_DIR")
            .env_remove("RAPLACE_CACHE_FILE")
            .env("HOME", base)
            .env("TEMP", base)
            .env("TMP", base)
            .arg("render")
            .args(args);
        success(command.output().unwrap());
    };
    render(&project, &[]);
    render(&linked.join("nested"), &[]);
    render(&linked, &[]);
    render(&linked, &["--output", "other"]);
    assert_eq!(text(&project, "hello"), "primary");
    assert_eq!(text(&linked, "hello"), "linked");
    assert_eq!(text(&linked, "other/hello"), "linked");
    let cache = base.join(if cfg!(windows) {
        "raplace/cache"
    } else {
        ".cache/raplace"
    });
    let indexes: Vec<_> = fs::read_dir(cache)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("index.json"))
        .collect();
    assert_eq!(indexes.len(), 3);
    assert!(indexes.iter().all(|path| path.is_file()));
    assert!(!project.join("build").exists());
}

#[test]
fn cache_overrides_and_named_archive_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "raplace.toml", "");
    write(root, "template/one.txt.j2", "one");
    write(root, "template/two.txt.j2", "two");
    let render = |args: &[&str], directory: &str, file: &str| {
        Command::new(BIN)
            .current_dir(root)
            .env("RAPLACE_CACHE_DIR", directory)
            .env("RAPLACE_CACHE_FILE", file)
            .args(args)
            .output()
            .unwrap()
    };
    success(render(&["render"], "env-cache", ""));
    assert!(root.join("env-cache/index.json").is_file());
    success(render(&["render", "--cache", "old-cache"], "", ""));
    assert!(root.join("old-cache/index.json").is_file());
    assert!(!render(&["render"], "env-cache", "env.tar").status.success());
    assert!(
        !render(
            &[
                "--cache-dir",
                "cli-cache",
                "render",
                "--cache-file",
                "cli.tar"
            ],
            "",
            "",
        )
        .status
        .success()
    );
    success(render(
        &["render", "--cache-dir", "cli-cache"],
        "env-cache",
        "env.tar",
    ));
    assert!(root.join("cli-cache/index.json").is_file());
    assert!(!root.join("env.tar").exists());
    success(render(&["render"], "", "env.tar"));
    assert!(root.join("env.tar.raplace/index.json").is_file());

    for (file, warn) in [
        ("archive", true),
        ("archive.tar.gz", true),
        ("archive.TAR", false),
    ] {
        let result = render(&["render", "--cache-file", file], "", "");
        let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
        success(result);
        assert_eq!(
            stderr.contains("should have a .tar extension"),
            warn,
            "{stderr}"
        );
        assert!(root.join(file).is_file());
    }

    let args = ["render", "--cache-file", "custom/archive.tar"];
    let archive = root.join("custom/archive.tar");
    let state = root.join("custom/archive.tar.raplace");
    let entries = || {
        tar::Archive::new(fs::File::open(&archive).unwrap())
            .entries()
            .unwrap()
            .count()
    };
    success(render(&args, "unused", "unused.tar"));
    assert_eq!(entries(), 2);
    let other_output = [
        "render",
        "--cache-file",
        "custom/archive.tar",
        "--output",
        "other",
    ];
    assert!(!render(&other_output, "", "").status.success());
    assert_eq!(entries(), 2);
    write(root, "template/one.txt.j2", "edited");
    success(render(&args, "", ""));
    assert_eq!(entries(), 3);
    fs::remove_file(root.join("template/two.txt.j2")).unwrap();
    success(render(&args, "", ""));
    assert_eq!(entries(), 1);
    assert!(!root.join("two.txt").exists());

    for before_archive_rename in [true, false] {
        fs::rename(state.join("index.json"), state.join("index.next")).unwrap();
        if before_archive_rename {
            fs::rename(&archive, state.join("archive.next")).unwrap();
        }
        success(render(&args, "", ""));
        assert!(state.join("index.json").is_file());
        assert!(!state.join("index.next").exists());
        assert_eq!(entries(), 1);
        assert_eq!(text(root, "one.txt"), "edited");
    }
}

#[test]
fn exported_cmake_module_renders_in_script_mode() {
    if Command::new("cmake").arg("--version").output().is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(dir, "base.toml", "[value]\ntext='one'\n");
    write(dir, "template/input.txt.j2", "{{ text }}");
    write(dir, "preview.env", "text=two\n");
    success(run(dir, BIN, &["cmake", "--file", "Raplace.cmake"]));
    write(
        dir,
        "render.cmake",
        r#"
cmake_minimum_required(VERSION 3.20)
include("${CMAKE_CURRENT_LIST_DIR}/Raplace.cmake")
set(RAPLACE_EXECUTABLE "$ENV{CHECK_RAPLACE}")
raplace_prepare_host(tool)
if(NOT tool STREQUAL RAPLACE_EXECUTABLE)
  message(FATAL_ERROR "Did not select the prebuilt host executable")
endif()
raplace_render(SOURCE_DIR "${CMAKE_CURRENT_LIST_DIR}" CONFIG_TYPES project CONFIG_FILE base.toml
  ENCODING ascii ENV preview.env OUTPUT_DIR "rendered files" CACHE_DIR archive)
set(mode)
if(CHECK)
  set(mode CHECK)
endif()
raplace_publish_snapshots(${mode} GENERATED_DIR "${CMAKE_CURRENT_LIST_DIR}/rendered files"
  DESTINATION_DIR "${CMAKE_CURRENT_LIST_DIR}/snapshots" FILES input.txt)
"#,
    );
    let render = |check| {
        Command::new("cmake")
            .current_dir(dir)
            .args([if check { "-DCHECK=ON" } else { "-DCHECK=OFF" }])
            .args(["-P", "render.cmake"])
            .env("CHECK_RAPLACE", BIN)
            .output()
            .unwrap()
    };
    success(render(false));
    assert_eq!(text(dir, "rendered files/input.txt"), "two");
    assert_eq!(text(dir, "snapshots/input.txt"), "two");
    success(render(true));
    write(dir, "preview.env", "text=three\n");
    let stale = render(true);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("Stale generated file"));
    assert_eq!(text(dir, "snapshots/input.txt"), "two");
    success(render(false));
    assert_eq!(text(dir, "snapshots/input.txt"), "three");
    assert!(dir.join("archive").is_dir());

    write(dir, ".raplace/config.toml", "[value]\ntext='project'\n");
    write(
        dir,
        ".raplace/cmake.json",
        r#"{"outputs":["input.txt"],"configureDepends":[".raplace/config.toml"],"snapshots":{"web":["input.txt"]}}"#,
    );
    success(
        Command::new("cmake")
            .current_dir(dir)
            .arg(format!("-DRAPLACE_EXECUTABLE={BIN}"))
            .args([
                "-DSCOPE=web",
                "-DCONFIG_TYPES=project",
                "-P",
                "Raplace.cmake",
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(text(dir, "input.txt"), "project");
    assert!(dir.join("build/templates/raplace/index.json").is_file());
    success(
        Command::new("cmake")
            .current_dir(dir)
            .arg(format!("-DRAPLACE_EXECUTABLE={BIN}"))
            .args([
                "-DSCOPE=web",
                "-DRAPLACE_CACHE_FILE=script cache/custom.tar",
                "-P",
                "Raplace.cmake",
            ])
            .output()
            .unwrap(),
    );
    assert!(dir.join("script cache/custom.tar").is_file());
    assert_eq!(
        text(dir, "build/templates/raplace/generated/input.txt"),
        "project"
    );

    write(
        dir,
        "CMakeLists.txt",
        r#"
cmake_minimum_required(VERSION 3.20)
project(check NONE)
include(Raplace.cmake)
raplace_configure_templates(templates SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}"
  OUTPUT_VARIABLE output EXECUTABLE_VARIABLE executable INCLUDE_OUTPUT_DIR)
raplace_configure_templates(templates SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}"
  OUTPUT_VARIABLE again)
get_directory_property(includes INCLUDE_DIRECTORIES)
get_directory_property(dependencies CMAKE_CONFIGURE_DEPENDS)
if(NOT output STREQUAL again OR NOT executable STREQUAL RAPLACE_EXECUTABLE
    OR NOT output IN_LIST includes
    OR NOT "${CMAKE_CURRENT_SOURCE_DIR}/.raplace/config.toml" IN_LIST dependencies)
  message(FATAL_ERROR "Did not configure the template target as requested")
endif()
"#,
    );
    success(
        Command::new("cmake")
            .current_dir(dir)
            .args(["-S", ".", "-B", "configured"])
            .arg(format!("-DRAPLACE_EXECUTABLE={BIN}"))
            .output()
            .unwrap(),
    );
    assert_eq!(
        text(dir, "configured/raplace/generated/input.txt"),
        "project"
    );
    assert!(
        fs::read_dir(dir.join("configured/raplace"))
            .unwrap()
            .any(|entry| entry.unwrap().path().join("index.json").is_file())
    );
    success(
        Command::new("cmake")
            .current_dir(dir)
            .args(["-S", ".", "-B", "custom-configured"])
            .args(["-DRAPLACE_CACHE_DIR=custom cache"])
            .arg(format!("-DRAPLACE_EXECUTABLE={BIN}"))
            .env("RAPLACE_CACHE_DIR", "unused env cache")
            .env("RAPLACE_CACHE_FILE", "unused env archive.tar")
            .output()
            .unwrap(),
    );
    assert!(
        dir.join("custom-configured/custom cache/index.json")
            .is_file()
    );
    assert_eq!(
        text(dir, "custom-configured/raplace/generated/input.txt"),
        "project"
    );
}

#[test]
fn cmake_ninja_rebuilds_only_on_output_change() {
    if Command::new("cmake").arg("--version").output().is_err()
        || Command::new("ninja").arg("--version").output().is_err()
    {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(dir, "base.toml", "[value]\ntext='base'\n");
    write(dir, "config dir/value.toml", "[value]\ntext='one'\n");
    write(dir, "template/input.txt.j2", "{{ text }}");
    let module = success(run(dir, BIN, &["cmake"]));
    success(run(dir, BIN, &["cmake", "--file", "Raplace.cmake"]));
    assert_eq!(text(dir, "Raplace.cmake"), module);
    write(
        dir,
        "CMakeLists.txt",
        r#"
cmake_minimum_required(VERSION 3.20)
project(check NONE)
include(Raplace.cmake)
raplace_add_target(templates EXECUTABLE "$ENV{CHECK_RAPLACE}"
  CONFIG_FILE base.toml CONFIG_DIR "config dir" ENCODING ascii OUTPUTS input.txt)
add_custom_command(OUTPUT "${CMAKE_BINARY_DIR}/consumer.txt"
  COMMAND "${CMAKE_COMMAND}" -E copy "${CMAKE_BINARY_DIR}/generated/input.txt" "${CMAKE_BINARY_DIR}/consumer.txt"
  DEPENDS "${CMAKE_BINARY_DIR}/generated/input.txt")
add_custom_target(consumer ALL DEPENDS "${CMAKE_BINARY_DIR}/consumer.txt")
add_dependencies(consumer templates)
"#,
    );
    success(
        Command::new("cmake")
            .current_dir(dir)
            .args(["-G", "Ninja", "-S", ".", "-B", "build"])
            .env("CHECK_RAPLACE", BIN)
            .output()
            .unwrap(),
    );
    assert_eq!(text(dir, "build/generated/input.txt"), "one");
    let build = || success(run(dir, "cmake", &["--build", "build"]));
    build();
    let modified = || {
        fs::metadata(dir.join("build/consumer.txt"))
            .unwrap()
            .modified()
            .unwrap()
    };
    let timestamp = modified();
    build();
    assert_eq!(modified(), timestamp);
    write(dir, "template/input.txt.j2", "{# new comment #}{{ text }}");
    build();
    assert_eq!(modified(), timestamp);
    write(dir, ".env.local", "text=updated\n");
    build();
    assert_eq!(text(dir, "build/consumer.txt"), "updated");
    write(dir, ".env.local", "text=café\n");
    assert!(!run(dir, "cmake", &["--build", "build"]).status.success());
    assert_eq!(text(dir, "build/consumer.txt"), "updated");
    fs::remove_file(dir.join(".env.local")).unwrap();
    build();
    assert_eq!(text(dir, "build/consumer.txt"), "one");
    write(
        dir,
        "config dir/value.toml",
        "[value]\ntext='fragment changed'\n",
    );
    build();
    assert_eq!(text(dir, "build/consumer.txt"), "fragment changed");
}

#[test]
fn git_hook_renders_without_staging() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    write(dir, "hook base.toml", "[value]\nname='base'\n");
    write(
        dir,
        "hook config/values.toml",
        "[value]\nname='directory'\n",
    );
    write(dir, "template/file.j2", "{{ name }}");
    write(dir, ".env", "name=repository");
    write(dir, ".env.local", "name=local");
    write(dir, ".gitignore", "/build/\n/file\n/.env.local\n");
    let git = |args: &[&str]| success(run(dir, "git", args));
    git(&["init", "-q"]);
    git(&["config", "user.name", "Raplace test"]);
    git(&["config", "commit.gpgsign", "false"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "core.hooksPath", ".hooks"]);
    let install = || {
        success(run(
            dir,
            BIN,
            &[
                "--config-file",
                "hook base.toml",
                "--config-dir",
                "hook config",
                "--encoding=ascii",
                "hook",
                "--install",
            ],
        ))
    };
    install();
    install();
    assert!(text(dir, ".hooks/pre-commit").contains("--encoding=ascii"));
    git(&[
        "add",
        ".gitignore",
        ".env",
        "hook base.toml",
        "hook config/values.toml",
        "template/file.j2",
    ]);
    git(&["commit", "-qm", "fixture"]);
    assert_eq!(text(dir, "file"), "local");
    assert!(!git(&["ls-files"]).lines().any(|line| line == "file"));
    write(dir, ".env.local", "name=changed");
    git(&["checkout", "-q", "--detach", "HEAD"]);
    assert_eq!(text(dir, "file"), "changed");
    write(dir, ".hooks/pre-commit", "#!/bin/sh\nexit 0\n");
    assert!(!run(dir, BIN, &["hook", "--install"]).status.success());
    assert_eq!(text(dir, ".hooks/pre-commit"), "#!/bin/sh\nexit 0\n");
}

#[test]
fn create_config_flag_prints_or_writes_and_default_overwrite_is_no() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let printed = success(run(root, BIN, &["--create-config"]));
    assert!(printed.contains("[[template]]"));
    assert!(!root.join("raplace.toml").exists());
    assert!(success(run(root, BIN, &["--create-config", "raplace.toml"])).is_empty());
    assert_eq!(text(root, "raplace.toml"), printed);
    write(root, "raplace.toml", "[value]\nproject='custom'\n");
    let declined = run(root, BIN, &["--create-config", "raplace.toml"]);
    assert!(declined.status.success() && declined.stdout.is_empty());
    assert!(String::from_utf8_lossy(&declined.stderr).ends_with("? [y/N] "));
    assert_eq!(text(root, "raplace.toml"), "[value]\nproject='custom'\n");
    assert!(
        !run(root, BIN, &["--create-config", "other.toml", "render"])
            .status
            .success()
    );
    assert!(!root.join("other.toml").exists());
}

#[test]
fn config_flags_select_only_the_requested_inputs() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write(root, ".raplace/config.toml", "[value]\nname='base'\n");
    write(
        root,
        ".raplace/values.toml",
        "[value]\nname='default dir'\n",
    );
    write(root, "chosen.toml", "[value]\nname='chosen file'\n");
    write(
        root,
        "parts/values.toml",
        "[value]\nname='chosen directory'\n",
    );
    write(root, "template/name.j2", "{{ name }}");
    for (args, expected) in [
        (&["render"][..], "default dir"),
        (&["--config-file", "chosen.toml", "render"], "chosen file"),
        (&["render", "--config", "chosen.toml"], "chosen file"),
        (&["render", "--config-dir", "parts"], "chosen directory"),
        (
            &[
                "render",
                "--config-file",
                "chosen.toml",
                "--config-dir",
                "parts",
            ],
            "chosen directory",
        ),
    ] {
        success(run(root, BIN, args));
        assert_eq!(text(root, "name"), expected);
    }
}

#[test]
fn nested_config_limit_and_worker_count_preserve_layer_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, ".raplace/config.toml", "[value]\nchoice='main'\n");
    write(root, ".raplace/top.toml", "[value]\ntop='top'\n");
    write(
        root,
        ".raplace/one/option.toml",
        "[value]\nfirst='one'\nchoice='one'\n",
    );
    write(
        root,
        ".raplace/two/option.toml",
        "[value]\nsecond='two'\nchoice='two'\n",
    );
    write(
        root,
        ".raplace/config.d/local.toml",
        "[value]\nchoice='local'\n",
    );
    write(
        root,
        ".raplace/a/b/c/d/e/f/deep.toml",
        "[value]\nsix='six'\n",
    );
    write(
        root,
        ".raplace/a/b/c/d/e/f/g/deep.toml",
        "[value]\nseven='seven'\n",
    );
    write(
        root,
        "template/result.j2",
        "{{ [choice, top, first|default('-'), second|default('-'), six|default('-'), seven|default('-')] | join(',') }}",
    );

    success(run(root, BIN, &["render", "--config-dir-recur-limit", "0"]));
    assert_eq!(text(root, "result"), "main,top,-,-,-,-");
    for jobs in ["1", "4"] {
        success(
            Command::new(BIN)
                .current_dir(root)
                .args(["render", "--config-dir", ".raplace"])
                .env("RAPLACE_JOBS", jobs)
                .output()
                .unwrap(),
        );
        assert_eq!(text(root, "result"), "local,top,one,two,six,-");
    }
    success(
        Command::new(BIN)
            .current_dir(root)
            .args(["render", "--config-dir-recur-limit", "7", "--jobs", "2"])
            .env("RAPLACE_JOBS", "invalid")
            .output()
            .unwrap(),
    );
    assert_eq!(text(root, "result"), "local,top,one,two,six,seven");
}

#[test]
fn safe_outputs_checked_content_and_partial_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "raplace.toml", "[value]\nword='committed'\n");
    write(root, ".env.local", "word=local\n");
    write(root, "template/greeting.jinja", "old {{ word }}");
    write(
        root,
        "template/result.j2",
        "{% include 'template/greeting.jinja' %}",
    );
    write(root, "result", "handwritten");
    let run_render = |extra: &[&str]| {
        let mut args = vec!["render", "--cache-dir", "cache", "--config-types=project"];
        args.extend_from_slice(extra);
        run(root, BIN, &args)
    };
    let failure = run_render(&[]);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("unowned output"));
    assert_eq!(text(root, "result"), "handwritten");
    success(run_render(&[
        "--allow-overwrite",
        "--manifest",
        "inputs.json",
    ]));
    assert_eq!(text(root, "result"), "old committed");
    assert!(!root.join("greeting.jinja").exists());
    let manifest: serde_json::Value = serde_json::from_str(&text(root, "inputs.json")).unwrap();
    assert!(
        manifest["inputs"].as_array().unwrap().iter().any(|value| {
            value.as_str().unwrap().replace('\\', "/") == "template/greeting.jinja"
        })
    );
    success(run_render(&["--check"]));
    write(root, "template/greeting.jinja", "new {{ word }}");
    assert!(!run_render(&["--check"]).status.success());
    assert_eq!(text(root, "result"), "old committed");
    success(run_render(&[]));
    assert_eq!(text(root, "result"), "new committed");

    let template = root.join("template/result.j2");
    write(root, "template/result.j2", "ONE");
    success(run_render(&[]));
    let timestamp = fs::metadata(&template).unwrap().modified().unwrap();
    write(root, "template/result.j2", "TWO");
    fs::File::options()
        .write(true)
        .open(template)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();
    success(run_render(&["--verify-content"]));
    assert_eq!(text(root, "result"), "TWO");
}

#[test]
fn staged_check_uses_the_index() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    success(run(root, "git", &["init"]));
    write(root, "raplace.toml", "[value]\nword='first'\n");
    write(root, "template/result.j2", "{{ word }}");
    write(root, "result", "first");
    success(run(root, "git", &["add", "."]));
    write(root, "result", "unstaged");
    success(run(root, BIN, &["hook", "--check-staged"]));
    success(run(root, "git", &["add", "result"]));
    write(root, "result", "first");
    assert!(!run(root, BIN, &["hook", "--check-staged"]).status.success());
}
