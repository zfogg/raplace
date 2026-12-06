use crate::{
    Cli,
    config::{self, Config},
};
use anyhow::{Context, Result};
use minijinja::{AutoEscape, Environment, UndefinedBehavior, Value};
use rayon::prelude::*;
use std::{fs, io::Write, path::Path};

pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .context("destination has no parent directory")?;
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

pub fn environment() -> Environment<'static> {
    let mut engine = Environment::new();
    engine.set_auto_escape_callback(|_| AutoEscape::None);
    engine.set_undefined_behavior(UndefinedBehavior::Strict);
    engine.set_keep_trailing_newline(true);
    crate::escape::register(&mut engine);
    engine
}

pub fn run(cli: &Cli) -> Result<()> {
    let root = cli.root.canonicalize()?;
    let config = Config::load(&root.join(&cli.config))?;
    let output = root.join(&cli.output);
    fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    let cache = root.join(&cli.cache);
    fs::create_dir_all(&cache)?;
    let sources = config.discover(&root, &cache.canonicalize()?, &output)?;
    let values = Value::from_serialize(config.context(&root, &cli.env)?);
    let engine = environment();
    let rendered: Result<Vec<_>> = sources
        .into_par_iter()
        .map(|(source, target)| {
            let template = config::text(&root.join(&source))?;
            let value = engine
                .render_str(&template, &values)
                .with_context(|| format!("rendering {}", source.display()))?;
            Ok((target, value))
        })
        .collect();
    rendered?
        .into_par_iter()
        .try_for_each(|(target, value)| publish(&output.join(target), value.as_bytes()))
}
