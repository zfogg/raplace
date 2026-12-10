use anyhow::{Context, Result, bail};
use ignore::{
    WalkBuilder,
    gitignore::{Gitignore, GitignoreBuilder},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Snapshot {
    membership: String,
    timestamps: Vec<Times>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Times {
    modified: SystemTime,
    created: Option<SystemTime>,
    size: u64,
    #[serde(default)]
    content: Option<[u8; 32]>,
}

struct Rule {
    base: PathBuf,
    matcher: Gitignore,
}

pub(super) fn snapshot(
    base: &Path,
    patterns: &[String],
    cache: &crate::cache::Location,
    verify_content: bool,
) -> Result<Snapshot> {
    let mut rules = Vec::new();
    let mut scopes = BTreeSet::new();
    if !patterns.is_empty() {
        let base = base
            .canonicalize()
            .with_context(|| format!("resolving watch base {}", base.display()))?;
        for pattern in patterns {
            let pattern = pattern.trim_end_matches(['\r', '\n']);
            if pattern.is_empty() || pattern.starts_with('#') {
                continue;
            }
            let (exclude, glob) = pattern
                .strip_prefix('!')
                .map_or((false, pattern), |glob| (true, glob));
            let (base, glob) = watch_base(&base, glob)?;
            let mut builder = GitignoreBuilder::new(&base);
            let rule = if exclude {
                format!("!{glob}")
            } else {
                glob.clone()
            };
            builder
                .add_line(None, &rule)
                .with_context(|| format!("invalid watch glob {pattern:?}"))?;
            rules.push(Rule {
                base: base.clone(),
                matcher: builder.build()?,
            });
            if !exclude {
                scopes.insert(scope(&base, &glob));
            }
        }
    }

    let mut files = BTreeMap::new();
    let mut scanned: Vec<PathBuf> = Vec::new();
    for start in scopes {
        if cache.excludes_watch(&start) || scanned.iter().any(|parent| start.starts_with(parent)) {
            continue;
        }
        match fs::symlink_metadata(&start) {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta) => {
                record(&start, &meta, &rules, &mut files, verify_content)?;
                continue;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("checking {}", start.display()));
            }
        }
        let cache = cache.to_owned();
        for item in WalkBuilder::new(&start)
            .standard_filters(false)
            .follow_links(false)
            .filter_entry(move |item| !cache.excludes_watch(item.path()))
            .build()
        {
            let item = item.with_context(|| format!("walking watch scope {}", start.display()))?;
            if item
                .file_type()
                .is_some_and(|kind| kind.is_file() || kind.is_symlink())
                && selected(item.path(), &rules)
            {
                let meta = item
                    .metadata()
                    .with_context(|| format!("checking {}", item.path().display()))?;
                files.insert(
                    item.path().to_owned(),
                    timestamps(item.path(), &meta, verify_content)?,
                );
            }
        }
        scanned.push(start);
    }

    let mut membership = blake3::Hasher::new();
    for path in files.keys() {
        let bytes = path.as_os_str().as_encoded_bytes();
        membership.update(&(bytes.len() as u64).to_le_bytes());
        membership.update(bytes);
    }
    Ok(Snapshot {
        membership: membership.finalize().to_hex().to_string(),
        timestamps: files.into_values().collect(),
    })
}

fn watch_base(base: &Path, glob: &str) -> Result<(PathBuf, String)> {
    let mut directory = base;
    let mut suffix = glob;
    let mut anchor = false;
    while let Some(rest) = suffix
        .strip_prefix("../")
        .or_else(|| suffix.strip_prefix("./"))
    {
        if suffix.starts_with("../") {
            directory = directory
                .parent()
                .with_context(|| format!("watch glob {glob:?} goes above the filesystem root"))?;
        }
        suffix = rest;
        anchor = true;
    }
    if suffix.is_empty() || suffix.split('/').any(|part| part == "..") {
        bail!("invalid watch glob {glob:?}; use parent components only at the beginning");
    }
    let pattern = if anchor && !suffix.starts_with('/') {
        format!("/{suffix}")
    } else {
        suffix.to_owned()
    };
    Ok((directory.to_owned(), pattern))
}

fn scope(base: &Path, glob: &str) -> PathBuf {
    let glob = glob.trim_end_matches('/');
    if !glob.contains('/') || glob.ends_with(' ') {
        return base.to_owned();
    }
    let mut start = base.to_owned();
    // An anchored literal prefix can start below the base. For patterns like
    // **/*.txt or lines with escapes we fall back to walking the whole base.
    for segment in glob.trim_start_matches('/').split('/') {
        if segment.contains(['*', '?', '[', '\\']) {
            break;
        }
        let mut components = Path::new(segment).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(component)), None) => start.push(component),
            _ => break,
        }
    }
    start
}

fn selected(path: &Path, rules: &[Rule]) -> bool {
    rules
        .iter()
        .rev()
        .filter(|rule| path.starts_with(&rule.base))
        .map(|rule| rule.matcher.matched_path_or_any_parents(path, false))
        .find(|matched| !matched.is_none())
        .is_some_and(|matched| matched.is_ignore())
}

fn record(
    path: &Path,
    meta: &fs::Metadata,
    rules: &[Rule],
    files: &mut BTreeMap<PathBuf, Times>,
    verify_content: bool,
) -> Result<()> {
    if (meta.is_file() || meta.is_symlink()) && selected(path, rules) {
        files.insert(path.to_owned(), timestamps(path, meta, verify_content)?);
    }
    Ok(())
}

fn timestamps(path: &Path, meta: &fs::Metadata, verify: bool) -> Result<Times> {
    let content = if verify && meta.is_file() {
        Some(*blake3::hash(&fs::read(path)?).as_bytes())
    } else {
        None
    };
    Ok(Times {
        modified: meta.modified()?,
        created: meta.created().ok(),
        size: meta.len(),
        content,
    })
}
