use super::*;
use serde_json::json;
use std::io::Cursor;

#[test]
fn explicit_file_and_default_discovery() -> Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    fs::write(root.join("raplace.toml"), "[value]\nname = 'base'\n")?;
    fs::create_dir(root.join(".raplace"))?;
    fs::write(root.join(".raplace/site.toml"), "[value]\nname = 'site'\n")?;
    fs::write(root.join("other.toml"), "[value]\nname = 'other'\n")?;
    assert_eq!(
        Config::load(root, None, None)?.context(root, &[])?,
        json!({"name": "site"})
    );
    for file in [PathBuf::from("other.toml"), root.join("other.toml")] {
        assert_eq!(
            Config::load(root, Some(&file), None)?.context(root, &[])?,
            json!({"name": "other"})
        );
    }
    assert!(Config::load(root, Some(Path::new("missing.toml")), None).is_err());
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
    let config = Config::load(root, None, dir)?;
    assert_eq!(
        config
            .template
            .iter()
            .map(|source| source.root.as_path())
            .collect::<Vec<_>>(),
        [Path::new("one"), Path::new("two")]
    );
    let context = config.context(root, &[])?;
    assert_eq!(
        context,
        json!({"group": {"choice": "last", "extra": true}, "certificate": "one\ntwo\n", "ENV_VALUE": "local"})
    );
    let both = Config::load(root, Some(Path::new("raplace.toml")), dir)?.context(root, &[])?;
    assert_eq!(both["base"], true);
    assert_eq!(
        both["group"],
        json!({"base": 1, "choice": "last", "extra": true})
    );
    Ok(())
}

#[test]
fn missing_empty_and_invalid_config_directories_report_the_path() -> Result<()> {
    let project = tempfile::tempdir()?;
    let root = project.path();
    assert!(Config::load(root, None, None).is_err());
    let dir = Some(Path::new(".raplace"));
    assert!(
        Config::load(root, None, dir)
            .err()
            .unwrap()
            .to_string()
            .contains(".raplace")
    );
    fs::create_dir(root.join(".raplace"))?;
    assert!(
        Config::load(root, None, dir)
            .err()
            .unwrap()
            .to_string()
            .contains("no TOML files")
    );
    for (content, problem) in [("bad TOML", "parsing"), ("typo = true", "validating")] {
        fs::write(root.join(".raplace/bad.toml"), content)?;
        let error = Config::load(root, None, dir).err().unwrap().to_string();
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
        Config::load(root, Some(&path), None)?.context(root, &[])?,
        json!({"project": "example"})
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
