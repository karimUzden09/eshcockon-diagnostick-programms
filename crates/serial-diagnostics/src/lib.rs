//! Live analysis and portable recordings shared by the reader and the desktop inspector.
use serde::{Deserialize, Serialize};

mod analyze;
mod archive;
mod live;
mod readings;

pub use analyze::{Analysis, Record, Status, StreamAnalyzer, analyze, demo};
pub use archive::{load, save};
pub use live::LiveDemo;
pub use readings::{Explanation, Field, explain};

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CHUNKS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Tx,
    Rx,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Raw,
    Hex,
    Dom2000,
    Emulator,
    Serial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub origin: Origin,
    pub profile: Option<String>,
    pub port: Option<String>,
    pub baud: Option<u32>,
    pub format: Option<String>,
    pub started_unix_ms: Option<u64>,
    pub notes: Vec<String>,
}

impl Settings {
    pub fn new(origin: Origin) -> Self {
        Self {
            origin,
            profile: None,
            port: None,
            baud: None,
            format: None,
            started_unix_ms: None,
            notes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Time of the read relative to the session start, if observed.
    pub at_us: Option<u64>,
    /// As recorded from the PC perspective. Never replaced by an inference.
    pub direction: Direction,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub settings: Settings,
    pub chunks: Vec<Chunk>,
    pub logs: Vec<LogFile>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            settings: Settings::new(Origin::Raw),
            chunks: Vec::new(),
            logs: Vec::new(),
        }
    }
}
