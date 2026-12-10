use anyhow::{Context, Result, bail, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub enum Selection {
    Directory(PathBuf),
    File(PathBuf),
}

impl Selection {
    fn file(path: PathBuf) -> Self {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tar"))
        {
            eprintln!(
                "raplace: warning: cache file {} should have a .tar extension (uncompressed tar archive)",
                path.display()
            );
        }
        Self::File(path)
    }
}

pub fn selection(cli: &crate::Cli) -> Result<Option<Selection>> {
    if let Some(path) = &cli.cache_dir {
        return Ok(Some(Selection::Directory(path.clone())));
    }
    if let Some(path) = &cli.cache_file {
        return Ok(Some(Selection::file(path.clone())));
    }
    let dir = std::env::var_os("RAPLACE_CACHE_DIR").filter(|value| !value.is_empty());
    let file = std::env::var_os("RAPLACE_CACHE_FILE").filter(|value| !value.is_empty());
    Ok(match (dir, file) {
        (Some(_), Some(_)) => bail!("set only one of RAPLACE_CACHE_DIR and RAPLACE_CACHE_FILE"),
        (Some(path), None) => Some(Selection::Directory(path.into())),
        (None, Some(path)) => Some(Selection::file(path.into())),
        (None, None) => None,
    })
}

#[derive(Clone)]
pub struct Location {
    pub directory: PathBuf,
    file: Option<PathBuf>,
}

impl Location {
    #[cfg(test)]
    pub fn for_test(directory: PathBuf) -> Self {
        Self {
            directory,
            file: None,
        }
    }

    pub fn resolve(
        cli: &crate::Cli,
        root: &Path,
        output: &Path,
        home: Option<&Path>,
    ) -> Result<Self> {
        let (directory, file) = match selection(cli)? {
            Some(Selection::File(path)) => {
                let path = root.join(path);
                let name = path
                    .file_name()
                    .context("cache file must have a filename")?;
                let parent = path.parent().context("cache file must have a parent")?;
                fs::create_dir_all(parent)?;
                let parent = parent.canonicalize()?;
                let mut sidecar = name.to_owned();
                sidecar.push(".raplace");
                (parent.join(sidecar), Some(parent.join(name)))
            }
            Some(Selection::Directory(path)) => (root.join(path), None),
            None => {
                let base = if cfg!(windows) {
                    std::env::temp_dir().join("raplace/cache")
                } else {
                    home.context("cannot find the home directory; set RAPLACE_CACHE_DIR or RAPLACE_CACHE_FILE")?
                        .join(".cache/raplace")
                };
                let mut key = blake3::Hasher::new();
                for path in [root, output] {
                    let bytes = path.as_os_str().as_encoded_bytes();
                    key.update(&(bytes.len() as u64).to_le_bytes());
                    key.update(bytes);
                }
                (base.join(key.finalize().to_hex().as_str()), None)
            }
        };
        fs::create_dir_all(&directory)?;
        Ok(Self {
            directory: directory.canonicalize()?,
            file,
        })
    }

    pub fn excludes_source(&self, path: &Path) -> bool {
        path == self.directory || self.is_fixed_archive(path)
    }

    pub fn excludes_watch(&self, path: &Path) -> bool {
        if self.file.is_some() {
            return self.is_fixed_archive(path) || path.starts_with(&self.directory);
        }
        if path.parent() != Some(&self.directory) {
            return false;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        matches!(name, "lock" | "index.json" | "commands.json") || is_archive(name)
    }

    fn is_fixed_archive(&self, path: &Path) -> bool {
        self.file
            .as_ref()
            .is_some_and(|file| equivalent(path, file))
    }

    pub fn check_output(&self, output: &Path, target: &Path) -> Result<()> {
        if self.file.is_some() {
            let path = output.join(target);
            ensure!(
                !path
                    .ancestors()
                    .any(|p| self.is_fixed_archive(p) || equivalent(p, &self.directory)),
                "template output conflicts with the cache: {}",
                path.display()
            );
        }
        Ok(())
    }
}

fn equivalent(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
    } else {
        left == right
    }
}

fn is_archive(name: &str) -> bool {
    name.starts_with("source-") && name.ends_with(".tar")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(unix)]
    #[serde(default)]
    pub execute_mode: u32,
}

impl Stamp {
    pub fn size(&self) -> u64 {
        self.size
    }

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
            #[cfg(unix)]
            execute_mode: meta.mode() & 0o100,
        }))
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub input: Stamp,
    #[serde(default)]
    pub source_digest: Option<[u8; 32]>,
    pub target: PathBuf,
    pub output: Option<Stamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered: Option<[u8; 32]>,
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
    location: &'a Location,
    _lock: File,
    pub index: Index,
}

impl<'a> Cache<'a> {
    pub fn open(location: &'a Location, root: &Path, destination: &Path) -> Result<Self> {
        let dir = &location.directory;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("lock"))?;
        lock.lock()?;
        if let Some(file) = &location.file {
            finish_replacement(dir, file)?;
            match fs::remove_file(dir.join("archive.next")) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        let index = match fs::read(dir.join("index.json")) {
            Ok(bytes) => {
                serde_json::from_slice::<Index>(&bytes).context("reading Raplace cache index")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Index::default(),
            Err(error) => return Err(error.into()),
        };
        if !index.archive.is_empty() && (index.root != root || index.destination != destination) {
            bail!(
                "cache {} belongs to another source or output directory",
                dir.display()
            );
        }
        if let Some(file) = &location.file {
            match fs::symlink_metadata(file) {
                Ok(metadata) => ensure!(
                    metadata.is_file() && !index.archive.is_empty(),
                    "cache archive is not a Raplace-owned regular file: {}",
                    file.display()
                ),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(Self {
            location,
            _lock: lock,
            index,
        })
    }

    fn archive_path(&self, index: &Index) -> PathBuf {
        self.location
            .file
            .clone()
            .unwrap_or_else(|| self.location.directory.join(&index.archive))
    }

    pub fn refresh(
        &self,
        root: &Path,
        destination: &Path,
        sources: BTreeMap<PathBuf, PathBuf>,
        verify_content: bool,
    ) -> Result<Index> {
        let mut archive = if self.index.archive.is_empty() {
            None
        } else {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .open(self.archive_path(&self.index))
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
                let (offset, bytes, source_digest) =
                    match old.filter(|entry| !verify_content && existing && entry.input == stamp) {
                        Some(entry) => (entry.offset, None, entry.source_digest),
                        None => {
                            let bytes = fs::read(&full)
                                .with_context(|| format!("reading {}", path.display()))?;
                            if Stamp::read(&full)?.as_ref() != Some(&stamp) {
                                bail!("template changed while reading: {}", path.display());
                            }
                            let digest = Some(*blake3::hash(&bytes).as_bytes());
                            match old.filter(|entry| existing && entry.source_digest == digest) {
                                Some(entry) => (entry.offset, None, digest),
                                None => (0, Some(bytes), digest),
                            }
                        }
                    };
                let previous = old.filter(|entry| entry.target == target);
                let output = previous.and_then(|entry| entry.output.clone());
                let rendered = previous.and_then(|entry| entry.rendered);
                Ok((
                    path,
                    Entry {
                        input: stamp,
                        source_digest,
                        target,
                        output,
                        rendered,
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
            let dir = &self.location.directory;
            let filename = tempfile::Builder::new()
                .prefix("source-")
                .suffix(".tar")
                .tempfile_in(dir)?;
            let mut builder = tar::Builder::new(ArchiveWriter::new(filename, 0));
            for (path, entry, bytes) in &mut checked {
                let bytes = match bytes.take() {
                    Some(bytes) => bytes,
                    None => read(archive.as_mut().context("missing previous archive")?, entry)?,
                };
                append(&mut builder, path, entry, &bytes)?;
            }
            index.end = builder.get_ref().offset;
            let file = builder.into_inner()?.buffer.into_inner()?;
            file.as_file().sync_data()?;
            if self.location.file.is_some() {
                file.persist(dir.join("archive.next"))?;
                index.archive = "fixed".into();
            } else {
                let (_, path) = file.keep()?;
                index.archive = path
                    .file_name()
                    .context("invalid archive path")?
                    .to_string_lossy()
                    .into_owned();
            }
        } else if added_bytes != 0
            || archive.as_ref().unwrap().metadata()?.len() != index.end + 1024
        {
            let mut archive = archive.take().unwrap();
            // The published offsets all precede end, including after an interrupted append.
            archive.seek(SeekFrom::Start(index.end))?;
            let mut builder = tar::Builder::new(ArchiveWriter::new(archive, index.end));
            for (path, entry, bytes) in &mut checked {
                if let Some(bytes) = bytes.take() {
                    append(&mut builder, path, entry, &bytes)?;
                }
            }
            index.end = builder.get_ref().offset;
            let archive = builder.into_inner()?.buffer.into_inner()?;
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
        if self.location.file.is_some() {
            match File::open(self.location.directory.join("archive.next")) {
                Ok(file) => return Ok(file),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(File::open(self.archive_path(index))?)
    }

    pub fn commit(&self, index: &Index) -> Result<()> {
        let dir = &self.location.directory;
        if let Some(file) = &self.location.file {
            if dir.join("archive.next").try_exists()? {
                crate::render::write(&dir.join("index.next"), &serde_json::to_vec(index)?)?;
                return finish_replacement(dir, file);
            }
        }
        if index == &self.index {
            return Ok(());
        }
        crate::render::write(&dir.join("index.json"), &serde_json::to_vec(index)?)?;
        if self.location.file.is_some() {
            return Ok(());
        }
        // The index is the commit point. Reclaim archives orphaned by compaction or an interrupted run.
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if is_archive(&name) && name != index.archive {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

// A fixed archive cannot change its name at compaction. Publish a pending index
// first so the next lock holder can finish either interrupted rename.
fn finish_replacement(dir: &Path, file: &Path) -> Result<()> {
    let index = dir.join("index.next");
    if index.try_exists()? {
        let archive = dir.join("archive.next");
        if archive.try_exists()? {
            fs::rename(archive, file)?;
        }
        fs::rename(index, dir.join("index.json"))?;
    }
    Ok(())
}

struct ArchiveWriter<W: Write> {
    buffer: BufWriter<W>,
    offset: u64,
}

impl<W: Write> ArchiveWriter<W> {
    fn new(file: W, offset: u64) -> Self {
        Self {
            buffer: BufWriter::with_capacity(128 * 1024, file),
            offset,
        }
    }
}

impl<W: Write> Write for ArchiveWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.buffer.write(bytes)?;
        self.offset += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.buffer.flush()
    }
}

fn append<W: Write>(
    builder: &mut tar::Builder<ArchiveWriter<W>>,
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
    entry.offset = builder.get_ref().offset - entry.input.size.div_ceil(512) * 512;
    Ok(())
}

pub fn read(archive: &mut File, entry: &Entry) -> Result<Vec<u8>> {
    archive.seek(SeekFrom::Start(entry.offset))?;
    let mut bytes = vec![0; entry.input.size.try_into()?];
    archive.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn read_next(
    archive: &mut BufReader<File>,
    offset: &mut u64,
    entry: &Entry,
) -> Result<Vec<u8>> {
    let distance = entry
        .offset
        .checked_sub(*offset)
        .context("overlapping cache entries")?;
    archive.seek_relative(distance.try_into()?)?;
    let mut bytes = vec![0; entry.input.size.try_into()?];
    archive.read_exact(&mut bytes)?;
    *offset = entry.offset + entry.input.size;
    Ok(bytes)
}
