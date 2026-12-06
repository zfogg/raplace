use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const BIN: &str = env!("CARGO_BIN_EXE_raplace");

fn fixture(scenario: &str) -> tempfile::TempDir {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let to = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &to);
            } else {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let project = tempfile::tempdir().unwrap();
    let files = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/config")
        .join(scenario);
    copy(&files, project.path());
    fs::create_dir(project.path().join("template")).unwrap();
    fs::write(
        project.path().join("template/choice.j2"),
        "{{ choice }} {{ keep }}",
    )
    .unwrap();
    project
}

fn render(root: &Path, flags: &[&str], input: Option<&[u8]>) -> Output {
    let mut child = Command::new(BIN)
        .current_dir(root)
        .arg("render")
        .args(flags)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = input {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    child.wait_with_output().unwrap()
}

#[test]
fn accepting_legacy_config_moves_it_and_continues_the_same_render() {
    for (case, source, flags) in [
        ("migrate", "raplace.toml", &[][..]),
        ("migrate", "raplace.toml", &["--config-dir", ".raplace"]),
        (
            "migrate",
            "raplace.toml",
            &["--config-file", "./raplace.toml"],
        ),
        (
            "misplaced",
            ".raplace/raplace.toml",
            &["--config-dir", ".raplace"],
        ),
        (
            "misplaced",
            ".raplace/raplace.toml",
            &["--config-file", ".raplace/raplace.toml"],
        ),
    ] {
        let project = fixture(case);
        let root = project.path();
        let source = root.join(source);
        let original = fs::read(&source).unwrap();
        let output = render(root, flags, Some(b"y\n"));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{case}, {flags:?}: {stderr}");
        assert!(stderr.contains("? [y/N] "));
        assert!(stderr.contains("config.toml"));
        assert!(!source.exists());
        assert_eq!(
            fs::read(root.join(".raplace/config.toml")).unwrap(),
            original
        );
        assert_eq!(
            fs::read_to_string(root.join("choice")).unwrap(),
            "site retained"
        );

        let second_run = render(root, flags, None);
        assert!(second_run.status.success(), "{:?}", second_run.stderr);
        assert!(
            second_run.stderr.is_empty(),
            "already-fixed configs never prompt"
        );
    }
}

#[test]
fn declining_or_disconnected_stdin_leaves_files_and_output_alone() {
    for (case, source) in [
        ("migrate", "raplace.toml"),
        ("misplaced", ".raplace/raplace.toml"),
    ] {
        for input in [Some(&b"n\n"[..]), Some(&b"\n"[..]), None] {
            let project = fixture(case);
            let root = project.path();
            let source = root.join(source);
            let original = fs::read(&source).unwrap();
            let output = render(root, &[], input);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success());
            assert!(
                stderr.contains("? [y/N] ") && stderr.contains("migration declined"),
                "{stderr}"
            );
            assert_eq!(fs::read(source).unwrap(), original);
            assert!(!root.join(".raplace/config.toml").exists());
            assert!(!root.join("choice").exists());
        }
    }
}

#[test]
fn conflicting_main_files_are_never_overwritten() {
    for (case, old) in [
        ("conflict", "raplace.toml"),
        ("collision", ".raplace/raplace.toml"),
    ] {
        let project = fixture(case);
        let root = project.path();
        let files: Vec<PathBuf> = [old, ".raplace/config.toml"]
            .map(|name| root.join(name))
            .into();
        let before: Vec<_> = files.iter().map(|path| fs::read(path).unwrap()).collect();
        let output = render(root, &["--config-dir", ".raplace"], None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(
            stderr.contains("delete or move one") && !stderr.contains("[y/N]"),
            "{stderr}"
        );
        for (file, before) in files.iter().zip(before) {
            assert_eq!(fs::read(file).unwrap(), before);
        }
        assert!(!root.join("choice").exists());
    }
}

#[test]
fn parallel_render_reports_template_errors_in_raplace_order() {
    let project = fixture("root");
    let root = project.path();
    for name in ["a.j2", "x.j2", "z.j2", "choice.j2"] {
        fs::write(root.join("template").join(name), "unused").unwrap();
    }
    for name in ["a.j2", "x.j2", "z.j2"] {
        fs::write(root.join("template").join(name), "{{ undefined_value }}").unwrap();
    }
    let output = render(root, &["--jobs", "4"], None);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.lines().next().unwrap().contains("a.j2"), "{stderr}");
    assert!(!root.join("choice").exists());
}
