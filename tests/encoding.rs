use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn raplace(project: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_raplace"));
    command.current_dir(project).args(["render", "--jobs", "2"]);
    command
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn rejected(output: Output, message: &str) -> String {
    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(diagnostic.contains(message), "{diagnostic}");
    diagnostic
}

#[test]
fn utf8_and_ascii_validate_source_and_rendered_output() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("template")).unwrap();
    fs::write(root.join("raplace.toml"), "[value]\nname = 'café'\n").unwrap();
    let input = root.join("template/msg.j2");
    fs::write(&input, "hello {{ name }}\n").unwrap();
    success(raplace(root).output().unwrap());
    assert_eq!(
        fs::read(root.join("msg")).unwrap(),
        "hello café\n".as_bytes()
    );
    rejected(
        raplace(root).arg("--encoding=ascii").output().unwrap(),
        "encoding output for",
    );
    fs::write(&input, "café\n").unwrap();
    rejected(
        raplace(root).arg("--encoding=ascii").output().unwrap(),
        "expected ASCII",
    );
    fs::write(&input, [0xff, 0xfe, b'x', 0]).unwrap();
    rejected(
        raplace(root).arg("--encoding=utf8").output().unwrap(),
        "invalid utf-8",
    );
    fs::write(&input, b"hello\r\nASCII\n").unwrap();
    success(raplace(root).arg("--encoding=ascii").output().unwrap());
    assert_eq!(fs::read(root.join("msg")).unwrap(), b"hello\r\nASCII\n");
}

#[test]
fn binary_preserves_literals_imports_captures_and_updates() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("template")).unwrap();
    let config = root.join("raplace.toml");
    fs::write(
        &config,
        r#"
[value]
caption = "é"
[import]
file = { path = "data.bin", encoding = "binary" }
inline = { base64 = "AP/\n +" }
"#,
    )
    .unwrap();
    let input = root.join("data.bin");
    let bytes = (0..=255).collect::<Vec<_>>();
    fs::write(&input, &bytes).unwrap();
    fs::write(root.join("template/output.bin.j2"),
        b"\xff\0\r\n{% set chunk %}{{ inline }}{% endset %}{% if caption == '\xc3\xa9' %}{{ file }}{{ chunk }}{{ caption }}{% endif %}\xfe\r\n"
    ).unwrap();
    success(raplace(root).arg("--encoding=binary").output().unwrap());
    let output = root.join("output.bin");
    assert_eq!(
        fs::read(&output).unwrap(),
        [&b"\xff\0\r\n"[..], &bytes, b"\0\xff\xfe\xc3\xa9\xfe\r\n"].concat()
    );
    fs::write(&input, b"\x81").unwrap();
    success(raplace(root).arg("--encoding=binary").output().unwrap());
    assert_eq!(
        fs::read(&output).unwrap(),
        b"\xff\0\r\n\x81\0\xff\xfe\xc3\xa9\xfe\r\n"
    );
    rejected(
        raplace(root).output().unwrap(),
        "binary imports require --encoding=binary",
    );
    fs::write(
        &config,
        "[import]\ninline = { base64 = 'secret invalid input' }\n",
    )
    .unwrap();
    let error = rejected(
        raplace(root).arg("--encoding=binary").output().unwrap(),
        "invalid base64 for import inline",
    );
    assert!(!error.contains("secret invalid input"));
}

#[test]
fn base64_from_files_and_toml_supports_all_three_encodings() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("template")).unwrap();
    fs::write(root.join("template/output.j2"), "{{ file }}|{{ inline }}").unwrap();
    let config = root.join("raplace.toml");
    let file = root.join("encoded.b64");

    for (encoding, encoded, decoded) in [
        ("ascii", "aGVsbG8K", &b"hello\n"[..]),
        ("utf8", "Y2Fmw6k=", "café".as_bytes()),
        ("binary", "AP/+", &b"\0\xff\xfe"[..]),
    ] {
        fs::write(&file, format!("{}\r\n {}\t", &encoded[..4], &encoded[4..])).unwrap();
        fs::write(&config, format!(
            "[import]\nfile = {{ path = 'encoded.b64', decode = 'base64', encoding = '{encoding}' }}\ninline = {{ base64 = '{encoded}', encoding = '{encoding}' }}\n"
        )).unwrap();
        success(
            raplace(root)
                .arg(format!("--encoding={encoding}"))
                .output()
                .unwrap(),
        );
        assert_eq!(
            fs::read(root.join("output")).unwrap(),
            [decoded, b"|", decoded].concat()
        );
    }

    fs::write(&file, "gQ==\n").unwrap();
    success(raplace(root).arg("--encoding=binary").output().unwrap());
    assert_eq!(fs::read(root.join("output")).unwrap(), b"\x81|\0\xff\xfe");
    rejected(
        raplace(root).output().unwrap(),
        "binary imports require --encoding=binary",
    );

    fs::write(&file, "Y2Fmw6k=").unwrap();
    fs::write(&config, "[import]\nfile = { path = 'encoded.b64', decode = 'base64' }\ninline = { base64 = 'Y2Fmw6k=', encoding = 'utf8' }\n").unwrap();
    success(raplace(root).output().unwrap());
    assert_eq!(
        fs::read(root.join("output")).unwrap(),
        "café|café".as_bytes()
    );
}

#[test]
fn binary_decodes_escaped_unicode_in_nested_data() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("template")).unwrap();
    fs::write(
        root.join("raplace.toml"),
        "[data]\njson = 'data.json'\ntoml = 'data.toml'\n",
    )
    .unwrap();
    fs::write(root.join("data.json"), br#"{"\u00e9":["\ud83d\ude00"]}"#).unwrap();
    fs::write(root.join("data.toml"), br#"value = "\U000000e9""#).unwrap();
    fs::write(
        root.join("template/result.j2"),
        b"{{ json['\xc3\xa9'][0] }}|{{ toml.value }}",
    )
    .unwrap();
    success(raplace(root).arg("--encoding=binary").output().unwrap());
    assert_eq!(fs::read(root.join("result")).unwrap(), "😀|é".as_bytes());
}

#[test]
fn base64_imports_reject_bad_input_and_mismatched_text_encodings() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("template")).unwrap();
    fs::write(root.join("template/output.j2"), "{{ value }}").unwrap();
    let file = root.join("encoded.b64");
    let config = root.join("raplace.toml");

    fs::write(&file, "secret invalid input").unwrap();
    fs::write(
        &config,
        "[import]\nvalue = { path = 'encoded.b64', decode = 'base64' }\n",
    )
    .unwrap();
    let error = rejected(
        raplace(root).output().unwrap(),
        "invalid base64 for import value",
    );
    assert!(error.contains("encoded.b64"));
    assert!(!error.contains("secret invalid input"));

    fs::write(&file, "/w==").unwrap();
    rejected(raplace(root).output().unwrap(), "invalid utf-8");
    for import in [
        "{ path = 'encoded.b64', decode = 'base64', encoding = 'ascii' }",
        "{ base64 = '/w==', encoding = 'ascii' }",
    ] {
        fs::write(&config, format!("[import]\nvalue = {import}\n")).unwrap();
        rejected(
            raplace(root).output().unwrap(),
            "expected ASCII bytes for import value",
        );
    }
}

#[test]
#[ignore = "generates an ephemeral private key using the installed GPG executable"]
fn gpg_reassembles_imports_signs_and_verifies_a_disposable_key() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let temp = tempfile::tempdir().unwrap();
    let signer = temp.path().join("signer");
    let recipient = temp.path().join("recipient");
    let home = temp.path().join("home");
    let project = temp.path().join("project");
    for path in [&signer, &recipient, &home, &project] {
        fs::create_dir(path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    struct Agent<'a> {
        project: &'a Path,
        home: &'static str,
    }
    impl Drop for Agent<'_> {
        fn drop(&mut self) {
            let _ = Command::new("gpgconf")
                .current_dir(self.project)
                .args(["--homedir", self.home, "--kill", "gpg-agent"])
                .output();
        }
    }
    // Git for Windows ships an MSYS GPG that also accepts relative paths.
    let signer = Agent {
        project: &project,
        home: "../signer",
    };
    let recipient = Agent {
        project: &project,
        home: "../recipient",
    };
    let gpg = |keyring: &Agent, args: &[&str]| {
        success(
            Command::new("gpg")
                .current_dir(&project)
                .arg("--homedir")
                .arg(keyring.home)
                .args([
                    "--batch",
                    "--yes",
                    "--pinentry-mode",
                    "loopback",
                    "--passphrase",
                    "",
                ])
                .args(args)
                .output()
                .expect("install GPG to run this test"),
        )
    };
    let identity = "Raplace Test <raplace-test@example.invalid>";
    gpg(
        &signer,
        &["--quick-generate-key", identity, "ed25519", "sign", "1d"],
    );
    gpg(
        &signer,
        &["--output", "export.bin", "--export-secret-keys", identity],
    );
    let key = fs::read(project.join("export.bin")).unwrap();
    fs::remove_file(project.join("export.bin")).unwrap();
    let start = key.len() / 4;
    let end = key.len() / 2;
    let third = end + (key.len() - end) / 2;
    let private = home.join(".raplace");
    fs::create_dir(&private).unwrap();
    fs::write(private.join("fragment.bin"), &key[start..end]).unwrap();
    fs::write(
        private.join("config.toml"),
        format!(
            r#"
[import]
fragment = {{ path = "~/.raplace/fragment.bin", encoding = "binary" }}
inline = {{ base64 = "{}" }}
"#,
            STANDARD.encode(&key[end..third])
        ),
    )
    .unwrap();
    fs::create_dir(project.join("template")).unwrap();
    let template = [
        &b"{% raw %}"[..],
        &key[..start],
        b"{% endraw %}{{ fragment }}{{ inline }}{% raw %}",
        &key[third..],
        b"{% endraw %}",
    ]
    .concat();
    fs::write(project.join("template/key.bin.j2"), template).unwrap();
    for config in [
        &["--config-types=system,user"][..],
        &["--config-file", "~/.raplace/config.toml"],
    ] {
        success(
            raplace(&project)
                .env("USERPROFILE", &home)
                .env("HOME", &home)
                .arg("--encoding=binary")
                .args(config)
                .output()
                .unwrap(),
        );
    }
    assert!(
        fs::read(project.join("key.bin")).unwrap() == key,
        "reassembled key differs"
    );
    gpg(&recipient, &["--import", "key.bin"]);
    fs::write(project.join("message"), "Raplace binary round-trip\n").unwrap();
    gpg(
        &recipient,
        &[
            "--local-user",
            identity,
            "--output",
            "message.sig",
            "--detach-sign",
            "message",
        ],
    );
    gpg(&signer, &["--verify", "message.sig", "message"]);
}
