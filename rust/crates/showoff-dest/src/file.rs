//! Saving an export as a file: named from a template, never overwriting,
//! written atomically.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::encode::Format;
use crate::error::DestError;
use crate::sys;
pub use crate::sys::LocalTime;

/// The default file name, without extension. `{date}` is `2026-11-30` and
/// `{time}` is `15.35.07`, both in the user's time zone.
pub const DEFAULT_NAME_TEMPLATE: &str = "ShowOff {date} at {time}";

/// Collision suffixes tried before giving up.
const MAX_SUFFIX: u32 = 10_000;

/// An export directory.
#[derive(Clone, Debug)]
pub struct FileDest {
    dir: PathBuf,
    template: String,
}

impl FileDest {
    /// Registry id of this destination.
    pub const ID: &'static str = "file";

    /// Saves into `dir` (created on first use) with the default template.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            template: DEFAULT_NAME_TEMPLATE.to_owned(),
        }
    }

    /// Replaces the name template. See [`render_name`].
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// The export directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file name, without extension, for a capture made at
    /// `created_unix_ms`.
    pub fn file_stem(&self, created_unix_ms: i64) -> String {
        render_name(&self.template, local_time(created_unix_ms))
    }

    /// Writes `bytes` as a new file named from the template and returns its
    /// path. An existing file is never replaced: the name gains ` (2)`,
    /// ` (3)` and so on.
    pub fn save(
        &self,
        bytes: &[u8],
        format: Format,
        created_unix_ms: i64,
    ) -> Result<PathBuf, DestError> {
        write_new(
            &self.dir,
            &self.file_stem(created_unix_ms),
            format.extension(),
            |file| file.write_all(bytes),
        )
    }

    /// Copies an existing file into the export directory under a template
    /// name, with the same no-overwrite rule.
    pub fn save_copy(
        &self,
        source: &Path,
        format: Format,
        created_unix_ms: i64,
    ) -> Result<PathBuf, DestError> {
        write_new(
            &self.dir,
            &self.file_stem(created_unix_ms),
            format.extension(),
            |file| {
                let mut input = fs::File::open(source)?;
                io::copy(&mut input, file).map(|_| ())
            },
        )
    }
}

/// Local calendar time for a Unix time in milliseconds. Falls back to UTC
/// arithmetic on the epoch if the system cannot convert it.
pub fn local_time(unix_ms: i64) -> LocalTime {
    sys::local_time(unix_ms.div_euclid(1000)).unwrap_or(LocalTime {
        year: 1970,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
    })
}

/// Fills a name template. `{date}` becomes `YYYY-MM-DD` and `{time}`
/// `HH.MM.SS`; path separators and control characters in the result are
/// replaced, so the name is always a single path component.
pub fn render_name(template: &str, at: LocalTime) -> String {
    let date = format!("{:04}-{:02}-{:02}", at.year, at.month, at.day);
    let time = format!("{:02}.{:02}.{:02}", at.hour, at.minute, at.second);
    let name: String = template
        .replace("{date}", &date)
        .replace("{time}", &time)
        .chars()
        .map(|c| {
            if c == '/' || c == ':' || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_start_matches('.').to_owned();
    if name.is_empty() {
        format!("ShowOff {date} at {time}")
    } else {
        name
    }
}

fn temp_path(dir: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".showoff-{}-{n}.tmp", std::process::id()))
}

fn candidate(dir: &Path, stem: &str, extension: &str, n: u32) -> PathBuf {
    if n <= 1 {
        dir.join(format!("{stem}.{extension}"))
    } else {
        dir.join(format!("{stem} ({n}).{extension}"))
    }
}

/// Writes a new file `dir/stem.extension` through `fill`, never replacing an
/// existing one.
///
/// The content goes to a hidden temporary file first and is then hard-linked
/// to the first free name, which either succeeds whole or fails with "already
/// exists": no reader sees a partial file and two writers cannot take the
/// same name. On a volume without hard links the file is created exclusively
/// and written in place instead.
pub fn write_new(
    dir: &Path,
    stem: &str,
    extension: &str,
    fill: impl Fn(&mut fs::File) -> io::Result<()>,
) -> Result<PathBuf, DestError> {
    fs::create_dir_all(dir).map_err(|e| DestError::io(dir, e))?;
    let temp = temp_path(dir);
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| fill(&mut file));
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(DestError::io(&temp, e));
    }
    let mut links_work = true;
    for n in 1..=MAX_SUFFIX {
        let path = candidate(dir, stem, extension, n);
        if links_work {
            match fs::hard_link(&temp, &path) {
                Ok(()) => {
                    let _ = fs::remove_file(&temp);
                    return Ok(path);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    log::debug!("hard link unavailable in {}: {e}", dir.display());
                    links_work = false;
                }
            }
        }
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = fs::remove_file(&temp);
                return match fill(&mut file) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        let _ = fs::remove_file(&path);
                        Err(DestError::io(&path, e))
                    }
                };
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                let _ = fs::remove_file(&temp);
                return Err(DestError::io(&path, e));
            }
        }
    }
    let _ = fs::remove_file(&temp);
    Err(DestError::io(
        candidate(dir, stem, extension, 1),
        io::Error::new(io::ErrorKind::AlreadyExists, "every numbered name is taken"),
    ))
}

/// Writes `bytes` to exactly `path`, replacing any file there, atomically
/// (temporary file, then rename). For a path the user chose in a save panel,
/// where replacing was already confirmed.
pub fn write_replace(path: &Path, bytes: &[u8]) -> Result<(), DestError> {
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir).map_err(|e| DestError::io(dir, e))?;
    let temp = temp_path(dir);
    let result = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&temp, path));
    result.map_err(|e| {
        let _ = fs::remove_file(&temp);
        DestError::io(path, e)
    })
}
