use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    changed: (i64, i64),
}

impl Stamp {
    pub fn read(path: &Path) -> Result<Option<Self>> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("checking {}", path.display()));
            }
        };
        if !meta.is_file() {
            bail!("expected a regular file: {}", path.display());
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Some(Self {
            size: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
        }))
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub input: Stamp,
    pub target: PathBuf,
    pub output: Option<Stamp>,
    pub offset: u64,
}

#[derive(Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Index {
    archive: String,
    end: u64,
    pub root: PathBuf,
    pub destination: PathBuf,
    pub context: String,
    pub entries: BTreeMap<PathBuf, Entry>,
}

pub struct Cache<'a> {
    dir: &'a Path,
    _lock: File,
    pub index: Index,
}

impl<'a> Cache<'a> {
    pub fn open(dir: &'a Path, root: &Path, destination: &Path) -> Result<Self> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("lock"))?;
        lock.lock()?;
        let index = match File::open(dir.join("index.json")) {
            Ok(file) => serde_json::from_reader::<_, Index>(std::io::BufReader::new(file))
                .context("reading Raplace cache index")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Index::default(),
            Err(error) => return Err(error.into()),
        };
        if !index.archive.is_empty() && (index.root != root || index.destination != destination) {
            bail!(
                "cache {} belongs to another source or output directory",
                dir.display()
            );
        }
        Ok(Self {
            dir,
            _lock: lock,
            index,
        })
    }

    pub fn refresh(
        &self,
        root: &Path,
        destination: &Path,
        sources: BTreeMap<PathBuf, PathBuf>,
    ) -> Result<Index> {
        let mut archive = if self.index.archive.is_empty() {
            None
        } else {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .open(self.dir.join(&self.index.archive))
            {
                Ok(file) if file.metadata()?.len() >= self.index.end => Some(file),
                Ok(_) => None,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            }
        };
        let existing = archive.is_some();
        let checked: Result<Vec<_>> = sources
            .into_par_iter()
            .map(|(path, target)| {
                let full = root.join(&path);
                let stamp = Stamp::read(&full)?
                    .with_context(|| format!("template disappeared: {}", path.display()))?;
                let old = self.index.entries.get(&path);
                let (offset, bytes) = match old.filter(|entry| existing && entry.input == stamp) {
                    Some(entry) => (entry.offset, None),
                    None => {
                        let bytes = fs::read(&full)
                            .with_context(|| format!("reading {}", path.display()))?;
                        if Stamp::read(&full)?.as_ref() != Some(&stamp) {
                            bail!("template changed while reading: {}", path.display());
                        }
                        (0, Some(bytes))
                    }
                };
                let output = old
                    .filter(|entry| entry.target == target)
                    .and_then(|entry| entry.output.clone());
                Ok((
                    path,
                    Entry {
                        input: stamp,
                        target,
                        output,
                        offset,
                    },
                    bytes,
                ))
            })
            .collect();
        let mut checked = checked?;
        checked.sort_unstable_by(|(a, ..), (b, ..)| a.cmp(b));

        let live: u64 = checked
            .iter()
            .map(|(_, entry, _)| 512 + entry.input.size.div_ceil(512) * 512)
            .sum();
        let removed = self.index.entries.keys().any(|path| {
            checked
                .binary_search_by(|(candidate, ..)| candidate.cmp(path))
                .is_err()
        });
        let added_bytes: u64 = checked
            .iter()
            .filter(|(_, _, bytes)| bytes.is_some())
            .map(|(_, entry, _)| 512 + entry.input.size.div_ceil(512) * 512)
            .sum();
        let compact =
            !existing || removed || self.index.end + added_bytes > live * 2 + 4 * 1024 * 1024;
        let mut index = Index {
            archive: self.index.archive.clone(),
            end: self.index.end,
            root: root.to_owned(),
            destination: destination.to_owned(),
            context: self.index.context.clone(),
            entries: BTreeMap::new(),
        };
        if compact {
            let filename = tempfile::Builder::new()
                .prefix("source-")
                .suffix(".tar")
                .tempfile_in(self.dir)?;
            let mut builder = tar::Builder::new(filename);
            for (path, entry, bytes) in &mut checked {
                let bytes = match bytes.take() {
                    Some(bytes) => bytes,
                    None => read(archive.as_mut().context("missing previous archive")?, entry)?,
                };
                append(&mut builder, path, entry, &bytes)?;
            }
            index.end = builder.get_mut().stream_position()?;
            let file = builder.into_inner()?;
            file.as_file().sync_data()?;
            let (_, path) = file.keep()?;
            index.archive = path
                .file_name()
                .context("invalid archive path")?
                .to_string_lossy()
                .into_owned();
        } else if added_bytes != 0
            || archive.as_ref().unwrap().metadata()?.len() != index.end + 1024
        {
            let mut archive = archive.take().unwrap();
            // The published offsets all precede end, including after an interrupted append.
            archive.seek(SeekFrom::Start(index.end))?;
            let mut builder = tar::Builder::new(archive);
            for (path, entry, bytes) in &mut checked {
                if let Some(bytes) = bytes.take() {
                    append(&mut builder, path, entry, &bytes)?;
                }
            }
            index.end = builder.get_mut().stream_position()?;
            let archive = builder.into_inner()?;
            archive.set_len(index.end + 1024)?;
            archive.sync_data()?;
        }
        index.entries = checked
            .into_iter()
            .map(|(path, entry, _)| (path, entry))
            .collect();
        Ok(index)
    }

    pub fn archive(&self, index: &Index) -> Result<File> {
        Ok(File::open(self.dir.join(&index.archive))?)
    }

    pub fn commit(&self, index: &Index) -> Result<()> {
        if index == &self.index {
            return Ok(());
        }
        crate::render::write(&self.dir.join("index.json"), &serde_json::to_vec(index)?)?;
        // The index is the commit point. Reclaim archives orphaned by compaction or an interrupted run.
        for entry in fs::read_dir(self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("source-") && name.ends_with(".tar") && name != index.archive {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

fn append<W: std::io::Write + Seek>(
    builder: &mut tar::Builder<W>,
    path: &Path,
    entry: &mut Entry,
    bytes: &[u8],
) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(entry.input.size);
    header.set_mode(0o644);
    header.set_entry_type(tar::EntryType::Regular);
    builder.append_data(&mut header, path, bytes)?;
    // The tar crate can insert a GNU long-name record before the regular header.
    entry.offset = builder.get_mut().stream_position()? - entry.input.size.div_ceil(512) * 512;
    Ok(())
}

pub fn read(archive: &mut File, entry: &Entry) -> Result<Vec<u8>> {
    archive.seek(SeekFrom::Start(entry.offset))?;
    let mut bytes = vec![0; entry.input.size.try_into()?];
    archive.read_exact(&mut bytes)?;
    Ok(bytes)
}
