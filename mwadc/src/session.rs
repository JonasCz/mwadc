//! Session directories (one per experiment run) and the console+file log.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::Serialize;

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// Print a line and append it to the current session's `log.txt`.
#[macro_export]
macro_rules! say {
    ($($t:tt)*) => { $crate::session::log_line(&format!($($t)*)) };
}

pub fn log_line(s: &str) {
    println!("{s}");
    if let Ok(mut g) = LOG.lock() {
        if let Some(f) = g.as_mut() {
            let _ = writeln!(f, "{s}");
        }
    }
}

pub struct Session {
    pub dir: PathBuf,
}

impl Session {
    pub fn create(base: &Path, tag: &str) -> Result<Session> {
        let dir = base.join(format!("{}_{tag}", timestamp()));
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let f = File::create(dir.join("log.txt"))?;
        *LOG.lock().unwrap() = Some(f);
        let s = Session { dir };
        say!("session: {}", s.dir.display());
        say!("command: {}", std::env::args().collect::<Vec<_>>().join(" "));
        Ok(s)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn write_json<T: Serialize>(&self, name: &str, v: &T) -> Result<()> {
        let p = self.path(name);
        fs::write(&p, serde_json::to_string_pretty(v)?).with_context(|| format!("writing {}", p.display()))
    }

    pub fn write_bytes(&self, name: &str, b: &[u8]) -> Result<()> {
        let p = self.path(name);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d)?;
        }
        fs::write(&p, b).with_context(|| format!("writing {}", p.display()))
    }
}

/// UTC `YYYYmmdd-HHMMSS`, without a date crate.
pub fn timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil-from-days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem / 60 % 60, rem % 60)
}

pub fn hexdump(base: u32, data: &[u8]) -> String {
    let mut s = String::new();
    for (i, row) in data.chunks(16).enumerate() {
        s.push_str(&format!("{:04x}:", base as usize + i * 16));
        for b in row {
            s.push_str(&format!(" {b:02x}"));
        }
        s.push('\n');
    }
    s
}
