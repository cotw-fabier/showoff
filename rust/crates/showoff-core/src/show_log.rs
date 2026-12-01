//! `show.log`: a show's switch log, JSON lines appended as things happen,
//! so a crash keeps the cut (`WAVE_20261201054417.md` decision 1).
//!
//! The first line of a take is its header ([`LogLine::Take`]); the last,
//! once the take is safe in `project.json`, is `"stopped"` (or
//! `"cancelled"`). A log whose take has neither was cut off by a crash and
//! is rebuilt at the next launch ([`Replay`]). A torn last line is ignored.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use showoff_timeline::{ShowAnnotation, ShowPlan};

/// One live source of a take, as the header records it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LogSource {
    /// The angle id it becomes.
    pub angle: String,
    /// The live scenes it serves.
    pub scenes: Vec<String>,
    /// Its directory, bundle-relative (`sources/<n>`).
    pub dir: String,
    /// The media id it becomes (`src-<n>`).
    pub media: String,
}

/// A take's header: everything needed to rebuild it after a crash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TakeHeader {
    /// Host time of show time 0.
    pub origin_host_ns: u64,
    /// The plan as the take started.
    pub plan: ShowPlan,
    /// The live sources, in recording order (audio rides on the first).
    pub sources: Vec<LogSource>,
    /// System audio is on the first source.
    pub system_audio: bool,
    /// The mic is on the first source.
    pub mic: bool,
    /// With no live source: the microphone file (bundle-relative) and its
    /// media id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<(String, String)>,
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LogLine {
    /// A take starts.
    Take(Box<TakeHeader>),
    /// A switch, stamped with its key's host time and show time.
    Switch {
        /// Show time.
        at_us: i64,
        /// The scene.
        scene: String,
        /// The key's host time.
        host_ns: u64,
    },
    /// Paused at this host time.
    Pause {
        /// Host time.
        host_ns: u64,
    },
    /// Resumed at this host time.
    Resume {
        /// Host time.
        host_ns: u64,
    },
    /// A live annotation left the screen.
    Annot(Box<ShowAnnotation>),
    /// A marker, show time.
    Marker {
        /// Show time.
        t_us: i64,
        /// Its label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// The take is in `project.json`.
    Stopped,
    /// The take was thrown away.
    Cancelled,
}

/// The log of the take in progress.
pub(crate) struct ShowLog {
    file: File,
}

impl ShowLog {
    /// Start a new log at `path` (the old one is replaced) with `header`.
    pub fn create(path: &Path, header: TakeHeader) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)?;
        let mut log = Self { file };
        log.append(&LogLine::Take(Box::new(header)));
        Ok(log)
    }

    /// Append one line. A failure is logged, never fatal: the recording
    /// matters more than its log.
    pub fn append(&mut self, line: &LogLine) {
        let mut bytes = match serde_json::to_vec(line) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("show.log: {e}");
                return;
            }
        };
        bytes.push(b'\n');
        if let Err(e) = self.file.write_all(&bytes).and_then(|()| self.file.flush()) {
            log::warn!("show.log: {e}");
        }
    }
}

/// Append one line to the log at `path` (after the take's session is gone).
pub(crate) fn append_to(path: &Path, line: &LogLine) {
    match OpenOptions::new().append(true).open(path) {
        Ok(file) => ShowLog { file }.append(line),
        Err(e) => log::warn!("show.log {}: {e}", path.display()),
    }
}

/// The lines of a log; a torn or unreadable line ends it.
pub(crate) fn read(path: &Path) -> std::io::Result<Vec<LogLine>> {
    let text = std::fs::read_to_string(path)?;
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(line) {
            Ok(parsed) => lines.push(parsed),
            Err(e) => {
                log::info!("show.log {}: stops at a bad line: {e}", path.display());
                break;
            }
        }
    }
    Ok(lines)
}

/// A take read back from its log.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Replay {
    pub header: TakeHeader,
    /// `(show time, scene)` in order.
    pub switches: Vec<(i64, String)>,
    /// Host `[from, to)`; a pause still open at the crash runs to `u64::MAX`.
    pub pauses: Vec<(u64, u64)>,
    pub annotations: Vec<ShowAnnotation>,
    /// `(show time, label)`.
    pub markers: Vec<(i64, Option<String>)>,
    /// Whether the take ended (stopped or cancelled).
    pub ended: bool,
}

/// The last take of a log, if it has one.
pub(crate) fn replay(lines: Vec<LogLine>) -> Option<Replay> {
    let mut take: Option<Replay> = None;
    for line in lines {
        match line {
            LogLine::Take(header) => {
                take = Some(Replay {
                    header: *header,
                    switches: Vec::new(),
                    pauses: Vec::new(),
                    annotations: Vec::new(),
                    markers: Vec::new(),
                    ended: false,
                });
            }
            other => {
                let Some(t) = take.as_mut() else {
                    continue;
                };
                match other {
                    LogLine::Switch { at_us, scene, .. } => t.switches.push((at_us, scene)),
                    LogLine::Pause { host_ns } => t.pauses.push((host_ns, u64::MAX)),
                    LogLine::Resume { host_ns } => {
                        if let Some(open) = t.pauses.last_mut()
                            && open.1 == u64::MAX
                        {
                            open.1 = host_ns;
                        }
                    }
                    LogLine::Annot(annotation) => t.annotations.push(*annotation),
                    LogLine::Marker { t_us, label } => t.markers.push((t_us, label)),
                    LogLine::Stopped | LogLine::Cancelled => t.ended = true,
                    LogLine::Take(_) => {}
                }
            }
        }
    }
    take
}
