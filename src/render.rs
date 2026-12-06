use crate::{
    Cli,
    cache::{self, Cache, Stamp},
    config::Config,
};
use anyhow::{Context, Result, bail, ensure};
use minijinja::{AutoEscape, Environment, UndefinedBehavior};
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufReader, Write},
    path::{Path, PathBuf},
};

pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    write_in(dir, path, bytes)
}

#[cfg(not(windows))]
fn write_in(dir: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.persist(path)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[cfg(windows)]
fn write_in(dir: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    // Open a regular file so publishing it needs only one rename, with no
    // extra Windows call to clear the temporary-file attribute.
    let mut temporary = tempfile::Builder::new().make_in(dir, |path| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    })?;
    temporary.write_all(bytes)?;
    let (file, mut temporary) = temporary.into_parts();
    drop(file);
    fs::rename(&temporary, path).with_context(|| format!("writing {}", path.display()))?;
    temporary.disable_cleanup(true);
    Ok(())
}

pub fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    write(path, bytes)
}

pub(crate) fn environment(encoding: crate::encoding::Encoding) -> Environment<'static> {
    let mut engine = Environment::new();
    engine.set_auto_escape_callback(|_| AutoEscape::None);
    engine.set_undefined_behavior(UndefinedBehavior::Strict);
    engine.set_keep_trailing_newline(true);
    crate::escape::register(&mut engine);
    crate::cstruct::register(&mut engine, encoding);
    engine
}

fn check_parent(output: &Path, path: &Path) -> Result<bool> {
    for (depth, parent) in path.ancestors().skip(1).enumerate() {
        if parent == output {
            return Ok(depth == 0);
        }
        match parent.canonicalize() {
            Ok(resolved) if resolved == parent && resolved.starts_with(output) => {
                return Ok(depth == 0);
            }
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

enum PriorOutput {
    Unchecked,
    Checked(Option<Stamp>),
}

struct Rendered<'a> {
    source: &'a PathBuf,
    entry: &'a cache::Entry,
    path: PathBuf,
    bytes: Vec<u8>,
    stamp: Option<Stamp>,
    parent_exists: bool,
}

type Published = (PathBuf, Option<Stamp>, [u8; 32]);

impl Rendered<'_> {
    fn publish(&self) -> Result<Published> {
        let digest = *blake3::hash(&self.bytes).as_bytes();
        let same = match self
            .entry
            .rendered
            .filter(|_| self.stamp.is_some() && self.stamp == self.entry.output)
        {
            Some(previous) => previous == digest,
            None => {
                self.stamp
                    .as_ref()
                    .is_some_and(|stamp| stamp.size() == self.bytes.len() as u64)
                    && fs::read(&self.path).is_ok_and(|existing| existing == self.bytes)
            }
        };
        if !same {
            if self.parent_exists {
                write_in(self.path.parent().unwrap(), &self.path, &self.bytes)?;
            } else {
                write(&self.path, &self.bytes)?;
            }
        }
        Ok((self.source.clone(), Stamp::read(&self.path)?, digest))
    }
}

fn publish_all(rendered: &[Rendered<'_>]) -> Result<Vec<Published>> {
    if !cfg!(target_os = "linux") {
        return rendered.par_iter().map(Rendered::publish).collect();
    }
    // Linux serializes directory changes. Limit the number of workers renaming
    // into a single directory while keeping unrelated directories independent.
    let mut directories = BTreeMap::<&Path, Vec<&Rendered<'_>>>::new();
    for job in rendered {
        directories
            .entry(job.path.parent().unwrap())
            .or_default()
            .push(job);
    }
    let lanes = directories
        .values()
        .flat_map(|jobs| jobs.chunks(jobs.len().div_ceil(4)))
        .collect::<Vec<_>>();
    let results: Result<Vec<Vec<_>>> = lanes
        .into_par_iter()
        .map(|jobs| jobs.iter().map(|job| job.publish()).collect())
        .collect();
    Ok(results?.into_iter().flatten().collect())
}

pub fn run(cli: &Cli) -> Result<()> {
    let root = Config::root(cli)?;
    let home = std::env::home_dir();
    let mut config = Config::load(
        &root,
        cli.config_file.as_deref(),
        cli.config_dir.as_deref(),
        home.as_deref(),
        cli.no_project,
        &mut std::io::stdin().lock(),
        &mut std::io::stderr().lock(),
    )?;
    let sources = config.take_sources();
    let output = root.join(&cli.output);
    fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    let directory = root.join(&cli.cache);
    fs::create_dir_all(&directory)?;
    let directory = directory.canonicalize()?;
    let cache = Cache::open(&directory, &root, &output)?;
    let (context, index) = rayon::join(
        || {
            let context = config.context(&root, &cli.env, home.as_deref(), &directory)?;
            ensure!(
                !cli.no_project || context.has_config_value(),
                "--no-project needs at least one template variable from user or system configuration"
            );
            let digest = context.digest(cli.encoding)?;
            Ok((context, digest))
        },
        || {
            cache.refresh(
                &root,
                &output,
                sources.discover(&root, &directory, &output)?,
            )
        },
    );
    let (context, digest) = context?;
    let mut index = index?;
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
                return Some(Ok((source, entry, PriorOutput::Unchecked)));
            }
            match Stamp::read(&output.join(&entry.target)) {
                Ok(Some(stamp)) if entry.output.as_ref() == Some(&stamp) => None,
                Ok(stamp) => Some(Ok((source, entry, PriorOutput::Checked(stamp)))),
                Err(error) => Some(Err(error)),
            }
        })
        .collect();
    let mut stale = stale?;
    stale.sort_unstable_by_key(|(_, entry, _)| entry.offset);
    let mut pending = Vec::with_capacity(stale.len());
    if !stale.is_empty() {
        let mut archive = BufReader::with_capacity(128 * 1024, cache.archive(&index)?);
        let mut offset = 0;
        for (source, entry, prior) in stale {
            let bytes = cache::read_next(&mut archive, &mut offset, entry)?;
            pending.push((source, entry, bytes, prior));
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

    let engine = environment(cli.encoding);
    let values = context.template_values(cli.encoding)?;
    let pending = crate::order::sorted(pending, |(source, ..)| source)?;
    ensure!(
        pending.is_empty() || output.canonicalize()? == output,
        "generated output directory was redirected: {}",
        output.display()
    );
    let rendered: Vec<Result<_>> = pending
        .into_par_iter()
        .map(|(source, entry, bytes, prior)| {
            let path = output.join(&entry.target);
            let parent_exists = check_parent(&output, &path)?;
            let stamp = match prior {
                PriorOutput::Unchecked => Stamp::read(&path)?,
                PriorOutput::Checked(stamp) => stamp,
            };
            let template = cli
                .encoding
                .source(&bytes)
                .with_context(|| format!("reading {}", source.display()))?;
            let value = engine
                .render_str(&template, &values)
                .with_context(|| format!("rendering {}", source.display()))?;
            let bytes = cli
                .encoding
                .output(value)
                .with_context(|| format!("encoding output for {}", source.display()))?;
            Ok(Rendered {
                source,
                entry,
                path,
                bytes,
                stamp,
                parent_exists,
            })
        })
        .collect();
    let rendered = rendered.into_iter().collect::<Result<Vec<_>>>()?;
    for (source, stamp, digest) in publish_all(&rendered)? {
        let entry = index.entries.get_mut(&source).unwrap();
        entry.output = stamp;
        entry.rendered = Some(digest);
    }
    for path in remove {
        fs::remove_file(path)?;
    }
    index.context = digest;
    cache.commit(&index)
}
