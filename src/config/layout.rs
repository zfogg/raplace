use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

const LEGACY: &str = "raplace.toml";
const DIRECTORY: &str = ".raplace";
const MAIN: &str = "config.toml";

pub(super) fn paths(
    root: &Path,
    file: Option<&Path>,
    dir: Option<&Path>,
    home: Option<&Path>,
    mut confirm: impl FnMut(&Path, &Path) -> Result<bool>,
) -> Result<Vec<PathBuf>> {
    let implicit = file.is_none() && dir.is_none();
    let file = file.map(|path| resolve(root, home, path)).transpose()?;
    let dir = dir
        .map(|path| {
            let path = resolve(root, home, path)?;
            if !path.is_dir() {
                bail!("cannot open config directory {}", path.display());
            }
            if is_managed(&path) {
                let project = path.parent().context("config directory has no parent")?;
                Ok(project.canonicalize()?.join(DIRECTORY))
            } else {
                Ok(path.canonicalize()?)
            }
        })
        .transpose()?;

    let mut result = Vec::new();
    let mut projects = Vec::new();
    let mut expected = None;
    if let Some(file) = &file {
        let parent = file.parent().context("config file has no parent")?;
        let name = file.file_name().context("config file has no name")?;
        if is_managed(parent) && (name == MAIN || name == LEGACY) {
            let project = parent
                .parent()
                .context("config directory has no parent")?
                .canonicalize()?;
            expected = Some(vec![project.join(DIRECTORY).join(MAIN)]);
            projects.push(project);
        } else if name == LEGACY {
            let project = parent.canonicalize()?;
            expected = Some(vec![
                project.join(LEGACY),
                project.join(DIRECTORY).join(MAIN),
            ]);
            projects.push(project);
        } else {
            result.push(
                file.canonicalize()
                    .with_context(|| format!("opening config file {}", file.display()))?,
            );
        }
    }

    if let Some(dir) = &dir {
        if is_managed(dir) {
            let project = dir
                .parent()
                .context("config directory has no parent")?
                .to_owned();
            if !projects.contains(&project) {
                projects.push(project);
            }
        }
    } else if file.is_none() {
        projects.push(root.to_owned());
    }

    for project in projects {
        result.extend(project_paths(&project, &mut confirm)?);
    }
    if let (Some(expected), Some(file)) = (expected, &file)
        && !expected.iter().any(|path| result.contains(path))
    {
        bail!("config file not found: {}", file.display());
    }
    if let Some(dir) = dir.filter(|path| !is_managed(path)) {
        let paths = fragments(&dir, false)?;
        if paths.is_empty() {
            bail!("no TOML files in config directory {}", dir.display());
        }
        result.extend(paths);
    }
    if result.is_empty()
        && implicit
        && let Some(path) = home.map(|home| home.join(".config/raplace/config.toml"))
        && present(&path)?
    {
        result.push(path);
    }
    if result.is_empty()
        && implicit
        && let Some(home) = home
        && present(&home.join(DIRECTORY))?
    {
        result.extend(project_paths(home, &mut confirm)?);
    }
    if result.is_empty() {
        bail!("no Raplace configuration found for {}", root.display());
    }
    let mut seen = BTreeSet::new();
    result.retain(|path| seen.insert(path.clone()));
    Ok(result)
}

fn resolve(root: &Path, home: Option<&Path>, path: &Path) -> Result<PathBuf> {
    if let Ok(tail) = path.strip_prefix("~") {
        return Ok(home
            .context("cannot resolve the home directory")?
            .join(tail));
    }
    Ok(root.join(path))
}

fn is_managed(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == DIRECTORY)
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("checking {}", path.display())),
    }
}

fn project_paths(
    project: &Path,
    confirm: &mut impl FnMut(&Path, &Path) -> Result<bool>,
) -> Result<Vec<PathBuf>> {
    let legacy = project.join(LEGACY);
    let dir = project.join(DIRECTORY);
    let old = present(&legacy)?;
    if !present(&dir)? {
        return Ok(if old { vec![legacy] } else { Vec::new() });
    }

    let main = dir.join(MAIN);
    let misplaced = dir.join(LEGACY);
    let mut has_main = present(&main)?;
    let has_misplaced = present(&misplaced)?;
    if old && has_main {
        return conflict(&legacy, &main);
    }
    if has_misplaced && (old || has_main) {
        return conflict(&misplaced, if old { &legacy } else { &main });
    }
    if old || has_misplaced {
        let from = if old { &legacy } else { &misplaced };
        if !confirm(from, &main)? {
            bail!(
                "configuration migration declined; move {} to {} to continue",
                from.display(),
                main.display()
            );
        }
        move_config(from, &main)?;
        has_main = true;
    }
    let mut result = if has_main { vec![main] } else { Vec::new() };
    result.extend(fragments(&dir, true)?);
    if result.is_empty() {
        bail!("no TOML files in config directory {}", dir.display());
    }
    Ok(result)
}

fn conflict(first: &Path, second: &Path) -> Result<Vec<PathBuf>> {
    bail!(
        "conflicting main configs {} and {}; delete or move one and rerun Raplace",
        first.display(),
        second.display()
    );
}

fn move_config(from: &Path, to: &Path) -> Result<()> {
    if !fs::symlink_metadata(from)?.is_file() {
        bail!("expected a regular file at {}", from.display());
    }
    let mut input = fs::File::open(from)?;
    let mut output =
        tempfile::NamedTempFile::new_in(to.parent().context("config destination has no parent")?)?;
    io::copy(&mut input, &mut output)?;
    output
        .as_file()
        .set_permissions(input.metadata()?.permissions())?;
    drop(input);
    output
        .persist_noclobber(to)
        .with_context(|| format!("moving {} to {}", from.display(), to.display()))?;
    fs::remove_file(from).with_context(|| {
        format!(
            "config saved to {}, but could not remove {}",
            to.display(),
            from.display()
        )
    })
}

fn fragments(dir: &Path, managed: bool) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in
        fs::read_dir(dir).with_context(|| format!("reading config directory {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "toml") || !entry.file_type()?.is_file() {
            continue;
        }
        let filename = entry.file_name();
        if managed && (filename == MAIN || filename == LEGACY) {
            continue;
        }
        paths.push(path);
    }
    crate::order::sorted(paths, |path| Path::new(path.file_name().unwrap()))
}
