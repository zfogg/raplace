use crate::{
    Cli,
    cache::{self, Cache, Stamp},
    config::Config,
};
use anyhow::{Context, Result, bail};
use minijinja::{AutoEscape, Environment, UndefinedBehavior, Value};
use rayon::prelude::*;
use std::{collections::BTreeSet, fs, io::Write, path::Path};

pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.persist(path)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

pub fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    write(path, bytes)
}

pub(crate) fn environment() -> Environment<'static> {
    let mut engine = Environment::new();
    engine.set_auto_escape_callback(|_| AutoEscape::None);
    engine.set_undefined_behavior(UndefinedBehavior::Strict);
    engine.set_keep_trailing_newline(true);
    crate::escape::register(&mut engine);
    engine
}

fn check_parent(output: &Path, path: &Path) -> Result<()> {
    for parent in path.ancestors().skip(1) {
        match parent.canonicalize() {
            Ok(resolved) if resolved == parent && resolved.starts_with(output) => return Ok(()),
            Ok(_) => bail!("generated file has a redirected parent: {}", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("resolving {}", parent.display()));
            }
        }
    }
    bail!(
        "generated file has no accessible parent: {}",
        path.display()
    )
}

pub fn run(cli: &Cli) -> Result<()> {
    let root = cli.root.canonicalize()?;
    let config = Config::load(
        &root,
        cli.config_file.as_deref(),
        cli.config_dir.as_deref(),
        std::env::home_dir().as_deref(),
        &mut std::io::stdin().lock(),
        &mut std::io::stderr().lock(),
    )?;
    let output = root.join(&cli.output);
    fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    let directory = root.join(&cli.cache);
    fs::create_dir_all(&directory)?;
    let directory = directory.canonicalize()?;
    let cache = Cache::open(&directory, &root, &output)?;
    let sources = config.discover(&root, &directory, &output)?;
    let context = config.context(&root, &cli.env)?;
    let digest = blake3::hash(&serde_json::to_vec(&context)?)
        .to_hex()
        .to_string();
    let mut index = cache.refresh(&root, &output, sources)?;
    let stale: Result<Vec<_>> = index
        .entries
        .par_iter()
        .filter_map(|(source, entry)| {
            if digest != cache.index.context
                || cache
                    .index
                    .entries
                    .get(source)
                    .is_none_or(|old| old.input != entry.input || old.target != entry.target)
            {
                return Some(Ok((source, entry)));
            }
            match Stamp::read(&output.join(&entry.target)) {
                Ok(Some(stamp)) if entry.output.as_ref() == Some(&stamp) => None,
                Ok(_) => Some(Ok((source, entry))),
                Err(error) => Some(Err(error)),
            }
        })
        .collect();
    let mut stale = stale?;
    stale.sort_unstable_by_key(|(_, entry)| entry.offset);
    let mut pending = Vec::with_capacity(stale.len());
    if !stale.is_empty() {
        let mut archive = cache.archive(&index)?;
        for (source, entry) in stale {
            let bytes = cache::read(&mut archive, entry)?;
            pending.push((source.clone(), entry.target.clone(), bytes));
        }
    }
    let targets: BTreeSet<_> = index.entries.values().map(|entry| &entry.target).collect();
    let mut remove = Vec::new();
    for entry in cache
        .index
        .entries
        .values()
        .filter(|entry| !targets.contains(&entry.target))
    {
        let path = output.join(&entry.target);
        check_parent(&output, &path)?;
        if let Some(stamp) = Stamp::read(&path)? {
            if entry.output.as_ref() != Some(&stamp) {
                bail!(
                    "removed template owns a modified output: {}",
                    path.display()
                );
            }
            remove.push(path);
        }
    }

    let engine = environment();
    let values = Value::from_serialize(context);
    let pending = crate::order::sorted(pending, |(source, ..)| source)?;
    let rendered: Vec<Result<_>> = pending
        .into_par_iter()
        .map(|(source, target, bytes)| {
            let path = output.join(target);
            check_parent(&output, &path)?;
            Stamp::read(&path)?;
            let template = std::str::from_utf8(&bytes)
                .with_context(|| format!("reading {}", source.display()))?;
            let value = engine
                .render_str(template, &values)
                .with_context(|| format!("rendering {}", source.display()))?;
            Ok((source, path, value))
        })
        .collect();
    let rendered = rendered.into_iter().collect::<Result<Vec<_>>>()?;
    let written: Result<Vec<_>> = rendered
        .into_par_iter()
        .map(|(source, path, value)| {
            publish(&path, value.as_bytes())?;
            Ok((source, Stamp::read(&path)?))
        })
        .collect();
    for (source, stamp) in written? {
        index.entries.get_mut(&source).unwrap().output = stamp;
    }
    for path in remove {
        fs::remove_file(path)?;
    }
    index.context = digest;
    cache.commit(&index)
}
