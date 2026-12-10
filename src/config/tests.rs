use super::*;
use serde_json::json;
use std::io::Cursor;

fn cache(root: &Path) -> crate::cache::Location {
    crate::cache::Location::for_test(root.join("cache"))
}

fn load(root: &Path, file: Option<&Path>, dir: Option<&Path>) -> Result<Config> {
    let paths = layout::paths_with_locations(
        root,
        file,
        dir,
        None,
        &layout::Locations::default(),
        layout::Discovery::default(),
        |_, _| Ok(true),
    )?;
    Config::read(&paths)
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/config")
        .join(name)
}

#[test]
fn fixtures_pin_config_order_and_main_precedence() -> Result<()> {
    for (scenario, expected, winner) in [
        ("root", &["raplace.toml"][..], "root"),
        ("order", &["config.toml", "z.toml", "a.toml", "x.toml"], "x"),
        ("fragments", &["z.toml", "a.toml"], "a"),
    ] {
        let root = fixture(scenario);
        let paths = layout::paths_with_locations(
            &root,
            None,
            None,
            None,
            &layout::Locations::default(),
            layout::Discovery::default(),
            |_, _| panic!("unexpected migration"),
        )?;
        let filenames: Vec<_> = paths
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(filenames, expected, "{scenario}");
        let context = load(&root, None, None)?
            .context(&root, &[], None, &cache(&root), Default::default())?
            .text;
        assert_eq!(context["choice"], winner, "{scenario}");
        if scenario == "order" {
            assert_eq!(context["keep"], "from main");
        }
    }
    Ok(())
}

#[test]
fn home_fixture_loads_before_project_and_can_be_selected_explicitly() -> Result<()> {
    let empty = tempfile::tempdir()?;
    let home = fixture("home");
    let locations = layout::Locations::default();
    for file in [None, Some(Path::new("~/.config/raplace/config.toml"))] {
        let paths = layout::paths_with_locations(
            empty.path(),
            file,
            None,
            Some(&home),
            &locations,
            layout::Discovery {
                types: if file.is_none() {
                    Types::USER_SYSTEM
                } else {
                    Types::default()
                },
                ..Default::default()
            },
            |_, _| Ok(false),
        )?;
        assert_eq!(paths.len(), 1);
        let config = Config::read(&paths)?;
        assert_eq!(
            config
                .context(
                    empty.path(),
                    &[],
                    None,
                    &cache(empty.path()),
                    Default::default()
                )?
                .text["choice"],
            "home"
        );
    }
    let paths = layout::paths_with_locations(
        &fixture("root"),
        None,
        None,
        Some(&home),
        &locations,
        layout::Discovery::default(),
        |_, _| Ok(false),
    )?;
    let local = Config::read(&paths)?;
    assert_eq!(
        local
            .context(
                empty.path(),
                &[],
                None,
                &cache(empty.path()),
                Default::default()
            )?
            .text["choice"],
        "root"
    );
    Ok(())
}

fn platform_layers(variables: &[(&str, &str)], user: &[&str], system: &[&str]) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let project = root.join("project");
    let home = root.join("home");
    let env = |name: &str| {
        variables
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| root.join(value).into_os_string())
    };
    let locations = layout::Locations::platform(Some(&home), env, &root);
    let mut expected = Vec::new();
    let append_external = |expected: &mut Vec<PathBuf>, paths: &[&str]| {
        for relative in paths {
            let main = root.join(relative);
            expected.push(main.clone());
            expected.push(main.with_file_name("config.d").join("fragment.toml"));
        }
    };
    append_external(&mut expected, system);
    expected.extend(
        [
            "home/.config/raplace/config.toml",
            "home/.raplace/config.toml",
            "home/.raplace/fragment.toml",
        ]
        .into_iter()
        .map(|path| root.join(path)),
    );
    append_external(&mut expected, user);
    expected.push(project.join("raplace.toml"));
    for (index, file) in expected.iter().enumerate() {
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(
            file,
            format!("[value]\nlayer_{index} = true\nlatest = {index}\n"),
        )?;
    }
    for explicit in [None, Some(Path::new("raplace.toml"))] {
        let paths = layout::paths_with_locations(
            &project,
            explicit,
            None,
            Some(&home),
            &locations,
            layout::Discovery::default(),
            |_, _| Ok(false),
        )?;
        assert_eq!(paths, expected);
        let values = Config::read(&paths)?
            .context(
                &project,
                &[],
                Some(&home),
                &cache(&project),
                Default::default(),
            )?
            .text;
        assert_eq!(values["latest"], expected.len() - 1);
        assert!((0..expected.len()).all(|index| values[&format!("layer_{index}")] == true));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
#[test]
fn windows_layers_project_roaming_user_and_program_data() -> Result<()> {
    platform_layers(
        &[("APPDATA", "roaming"), ("PROGRAMDATA", "program-data")],
        &["roaming/raplace/config.toml"],
        &["program-data/raplace/config.toml"],
    )
}

#[cfg(target_os = "macos")]
#[test]
fn macos_layers_project_user_library_and_system_library() -> Result<()> {
    platform_layers(
        &[],
        &["home/Library/Application Support/raplace/config.toml"],
        &[
            "Library/Application Support/raplace/config.toml",
            "etc/raplace/config.toml",
            "usr/local/etc/raplace/config.toml",
        ],
    )
}

#[cfg(target_os = "linux")]
#[test]
fn linux_layers_project_user_and_system_directories() -> Result<()> {
    platform_layers(
        &[("XDG_CONFIG_HOME", "xdg-user")],
        &["xdg-user/raplace/config.toml"],
        &[
            "usr/share/raplace/config.toml",
            "etc/xdg/raplace/config.toml",
            "etc/raplace/config.toml",
            "usr/local/etc/raplace/config.toml",
        ],
    )
}

#[test]
fn invalid_fixture_names_the_bad_fragment() {
    let error = load(&fixture("invalid"), None, None)
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("parsing") && error.contains("site.toml"),
        "{error}"
    );
}

#[test]
fn local_import_configuration_replaces_the_full_import() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join(".raplace"))?;
    fs::write(
        root.join(".raplace/config.toml"),
        "[import]\nkey = { path = 'missing.bin', encoding = 'binary' }\n",
    )?;
    fs::write(
        root.join(".raplace/extra.toml"),
        "[import]\nkey = { base64 = '/w==' }\n",
    )?;
    let config = load(root, None, None)?;
    let values = config.context(root, &[], None, &cache(root), Default::default())?;
    assert_eq!(values.binary["key"], [0xff]);
    assert!(values.text.is_empty());
    Ok(())
}

#[test]
fn explicit_file_and_default_discovery() -> Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    fs::write(root.join("raplace.toml"), "[value]\nname = 'base'\n")?;
    fs::create_dir(root.join(".raplace"))?;
    fs::write(root.join(".raplace/site.toml"), "[value]\nname = 'site'\n")?;
    fs::write(root.join("other.toml"), "[value]\nname = 'other'\n")?;
    assert_eq!(
        load(root, None, None)?
            .context(root, &[], None, &cache(root), Default::default())?
            .text,
        *json!({"name": "site"}).as_object().unwrap()
    );
    for file in [PathBuf::from("other.toml"), root.join("other.toml")] {
        assert_eq!(
            load(root, Some(&file), None)?
                .context(root, &[], None, &cache(root), Default::default())?
                .text,
            *json!({"name": "other"}).as_object().unwrap()
        );
    }
    assert!(load(root, Some(Path::new("missing.toml")), None).is_err());
    Ok(())
}

#[test]
fn fragments_merge_in_order_and_preserve_repository_relative_imports() -> Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    fs::create_dir(root.join("parts"))?;
    fs::write(
        root.join("raplace.toml"),
        "[value]\nbase = true\n[ value.group ]\nbase = 1\n",
    )?;
    fs::write(
        root.join("parts/z.toml"),
        "env = ['overlay.env']\n[[template]]\nroot = 'two'\n[value.group]\nchoice = 'last'\n",
    )?;
    fs::write(
        root.join("parts/a.toml"),
        "[[template]]\nroot = 'one'\n[value.group]\nchoice = 'first'\nextra = true\n[import]\ncertificate = 'key.pem'\n",
    )?;
    fs::write(root.join("parts/notes.txt"), "ignored")?;
    fs::create_dir(root.join("parts/directory.toml"))?;
    fs::write(root.join("key.pem"), "one\ntwo\n")?;
    fs::write(root.join("overlay.env"), "ENV_VALUE=local\n")?;
    let dir = Some(Path::new("parts"));
    let config = load(root, None, dir)?;
    assert_eq!(
        config
            .template
            .iter()
            .map(|source| source.root.as_path())
            .collect::<Vec<_>>(),
        [Path::new("two"), Path::new("one")]
    );
    let context = config
        .context(root, &[], None, &cache(root), Default::default())?
        .text;
    assert_eq!(
        Value::Object(context),
        json!({"group": {"choice": "first", "extra": true}, "certificate": "one\ntwo\n", "ENV_VALUE": "local"})
    );
    let both = load(root, Some(Path::new("raplace.toml")), dir)?
        .context(root, &[], None, &cache(root), Default::default())?
        .text;
    assert_eq!(both["base"], true);
    assert_eq!(
        both["group"],
        json!({"base": 1, "choice": "first", "extra": true})
    );
    Ok(())
}

#[test]
fn missing_empty_and_invalid_config_directories_report_the_path() -> Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    assert!(load(root, None, None).is_err());
    let dir = Some(Path::new(".raplace"));
    assert!(
        load(root, None, dir)
            .err()
            .unwrap()
            .to_string()
            .contains(".raplace")
    );
    fs::create_dir(root.join(".raplace"))?;
    assert!(
        load(root, None, dir)
            .err()
            .unwrap()
            .to_string()
            .contains("no TOML files")
    );
    for (content, problem) in [("bad TOML", "parsing"), ("typo = true", "validating")] {
        fs::write(root.join(".raplace/bad.toml"), content)?;
        let error = load(root, None, dir).err().unwrap().to_string();
        assert!(
            error.contains(problem) && error.contains("bad.toml"),
            "{error}"
        );
    }
    Ok(())
}

#[test]
fn starter_prints_and_creates_a_valid_toml_file() -> Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    let path = root.join("settings/raplace.toml");
    let mut output = Vec::new();
    let mut prompt = Vec::new();
    create(None, &mut Cursor::new(b""), &mut output, &mut prompt)?;
    assert_eq!(output, STARTER.as_bytes());
    assert!(prompt.is_empty());
    output.clear();
    create(Some(&path), &mut Cursor::new(b""), &mut output, &mut prompt)?;
    assert_eq!(fs::read(&path)?, STARTER.as_bytes());
    assert!(output.is_empty() && prompt.is_empty());
    assert_eq!(
        load(root, Some(&path), None)?
            .context(root, &[], None, &cache(root), Default::default())?
            .text,
        *json!({"project": "example"}).as_object().unwrap()
    );
    Ok(())
}

#[test]
fn overwrite_requires_a_positive_response() -> Result<()> {
    let project = tempfile::tempdir()?;
    let path = project.path().join("raplace.toml");
    for (answer, expected) in [
        ("", "original"),
        ("\n", "original"),
        ("n\n", "original"),
        ("maybe\n", "original"),
        ("Y\n", STARTER),
        ("yes\n", STARTER),
    ] {
        fs::write(&path, "original")?;
        let mut output = Vec::new();
        let mut prompt = Vec::new();
        create(
            Some(&path),
            &mut Cursor::new(answer),
            &mut output,
            &mut prompt,
        )?;
        assert_eq!(fs::read_to_string(&path)?, expected);
        assert!(String::from_utf8(prompt)?.ends_with("? [y/N] "));
        assert!(output.is_empty());
    }
    assert!(
        create(
            Some(project.path()),
            &mut Cursor::new("y\n"),
            &mut Vec::new(),
            &mut Vec::new()
        )
        .is_err()
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn create_rejects_symlinks() -> Result<()> {
    let project = tempfile::tempdir()?;
    let target = project.path().join("original");
    let link = project.path().join("raplace.toml");
    fs::write(&target, "original")?;
    std::os::unix::fs::symlink(&target, &link)?;
    assert!(
        create(
            Some(&link),
            &mut Cursor::new("y\n"),
            &mut Vec::new(),
            &mut Vec::new()
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(target)?, "original");
    Ok(())
}
