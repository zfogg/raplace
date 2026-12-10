use super::{Kind, Types};
use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

const LEGACY: &str = "raplace.toml";
const DIRECTORY: &str = ".raplace";
const MAIN: &str = "config.toml";

pub(super) struct Discovery<'a> {
    pub types: Types,
    pub start: Option<&'a Path>,
    pub recur_limit: usize,
}

#[cfg(test)]
impl Default for Discovery<'_> {
    fn default() -> Self {
        Self {
            types: Types::default(),
            start: None,
            recur_limit: super::DEFAULT_RECUR_LIMIT,
        }
    }
}

#[derive(Default)]
pub(super) struct Locations {
    user: Vec<PathBuf>,
    system: Vec<PathBuf>,
}

impl Locations {
    pub(super) fn platform(
        home: Option<&Path>,
        variable: impl Fn(&str) -> Option<OsString>,
        system_root: &Path,
    ) -> Self {
        let mut paths = Self::default();
        let absolute = |name| {
            variable(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let config = |directory: PathBuf| directory.join("raplace/config.toml");
        match std::env::consts::OS {
            "windows" => {
                paths.user.extend(absolute("APPDATA").map(config));
                paths.system.extend(absolute("PROGRAMDATA").map(config));
            }
            "macos" => {
                paths
                    .user
                    .extend(home.map(|home| config(home.join("Library/Application Support"))));
                paths
                    .system
                    .push(config(system_root.join("Library/Application Support")));
                paths.system.push(config(system_root.join("etc")));
                paths.system.push(config(system_root.join("usr/local/etc")));
            }
            _ => {
                paths.user.extend(absolute("XDG_CONFIG_HOME").map(config));
                paths.system.push(config(system_root.join("usr/share")));
                if let Some(directories) =
                    variable("XDG_CONFIG_DIRS").filter(|dirs| !dirs.is_empty())
                {
                    // XDG gives the highest priority first. Raplace merges from low to high.
                    let directories: Vec<_> = std::env::split_paths(&directories)
                        .filter(|path| path.is_absolute())
                        .collect();
                    paths
                        .system
                        .extend(directories.into_iter().rev().map(config));
                } else {
                    paths.system.push(config(system_root.join("etc/xdg")));
                }
                paths.system.push(config(system_root.join("etc")));
                paths.system.push(config(system_root.join("usr/local/etc")));
            }
        }
        paths
    }
}

pub(super) fn project_root(start: &Path) -> Result<Option<PathBuf>> {
    for directory in start.ancestors() {
        if present(&directory.join(LEGACY))? || present(&directory.join(DIRECTORY))? {
            return Ok(Some(directory.to_owned()));
        }
    }
    Ok(None)
}

pub(super) fn paths(
    root: &Path,
    file: Option<&Path>,
    dir: Option<&Path>,
    home: Option<&Path>,
    discovery: Discovery<'_>,
    confirm: impl FnMut(&Path, &Path) -> Result<bool>,
) -> Result<Vec<PathBuf>> {
    let locations = Locations::platform(home, |name| std::env::var_os(name), Path::new("/"));
    paths_with_locations(root, file, dir, home, &locations, discovery, confirm)
}

pub(super) fn paths_with_locations(
    root: &Path,
    file: Option<&Path>,
    dir: Option<&Path>,
    home: Option<&Path>,
    locations: &Locations,
    discovery: Discovery<'_>,
    mut confirm: impl FnMut(&Path, &Path) -> Result<bool>,
) -> Result<Vec<PathBuf>> {
    let Discovery {
        types,
        start,
        recur_limit,
    } = discovery;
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
    } else if file.is_none() && types.contains(Kind::Project) {
        projects.push(root.to_owned());
    }

    for project in &projects {
        result.extend(project_paths(project, false, recur_limit, &mut confirm)?);
    }
    if let (Some(expected), Some(file)) = (expected, &file)
        && !expected.iter().any(|path| result.contains(path))
    {
        bail!("config file not found: {}", file.display());
    }
    if let Some(dir) = dir.filter(|path| !is_managed(path)) {
        let paths = fragments(&dir, false, recur_limit)?;
        if paths.is_empty() {
            bail!("no TOML files in config directory {}", dir.display());
        }
        result.extend(paths);
    }
    let mut layers = Vec::new();
    if types.contains(Kind::System) {
        for path in &locations.system {
            layers.extend(external_group(path, recur_limit)?);
        }
    }
    if types.contains(Kind::User) {
        if let Some(home) = home {
            layers.extend(external_group(
                &home.join(".config/raplace/config.toml"),
                recur_limit,
            )?);
            if present(&home.join(DIRECTORY))? {
                layers.extend(project_paths(home, true, recur_limit, &mut confirm)?);
            }
        }
        for path in &locations.user {
            layers.extend(external_group(path, recur_limit)?);
        }
    }
    if types.contains(Kind::Parent) {
        let ancestors: Vec<_> = start.unwrap_or(root).ancestors().skip(1).collect();
        for parent in ancestors.into_iter().rev() {
            if !projects.iter().any(|project| project == parent)
                && (present(&parent.join(LEGACY))? || present(&parent.join(DIRECTORY))?)
            {
                layers.extend(project_paths(parent, false, recur_limit, &mut confirm)?);
            }
        }
    }
    layers.extend(result);
    if layers.is_empty() {
        bail!(
            "no Raplace configuration found for {} with --config-types {types}",
            root.display()
        );
    }
    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    for path in layers.into_iter().rev() {
        let canonical = path
            .canonicalize()
            .with_context(|| format!("opening config file {}", path.display()))?;
        if seen.insert(canonical) {
            unique.push(path);
        }
    }
    unique.reverse();
    Ok(unique)
}

fn external_group(main: &Path, recur_limit: usize) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if present(main)? {
        files.push(main.to_owned());
    }
    let dir = main.with_file_name("config.d");
    if present(&dir)? {
        files.extend(fragments(&dir, false, recur_limit)?);
    }
    Ok(files)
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
    user_level: bool,
    recur_limit: usize,
    confirm: &mut impl FnMut(&Path, &Path) -> Result<bool>,
) -> Result<Vec<PathBuf>> {
    let legacy = project.join(LEGACY);
    let dir = project.join(DIRECTORY);
    let old = !user_level && present(&legacy)?;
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
    result.extend(fragments(&dir, true, recur_limit)?);
    let fragments_dir = dir.join("config.d");
    if recur_limit > 0 && present(&fragments_dir)? {
        result.extend(fragments(&fragments_dir, false, recur_limit - 1)?);
    }
    if result.is_empty() && !user_level {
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

fn fragments(dir: &Path, managed: bool, recur_limit: usize) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut pending = vec![(dir.to_owned(), 0)];
    while let Some((directory, depth)) = pending.pop() {
        for entry in fs::read_dir(&directory)
            .with_context(|| format!("reading config directory {}", directory.display()))?
        {
            let entry = entry?;
            let kind = entry.file_type()?;
            let name = entry.file_name();
            if managed && depth == 0 && (name == MAIN || name == LEGACY || name == "config.d") {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() && depth < recur_limit {
                pending.push((path, depth + 1));
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "toml") {
                paths.push(path);
            }
        }
    }
    crate::order::sorted(paths, |path| path.strip_prefix(dir).unwrap())
}
