//! A small rolling log at %LocalAppData%\Endfeather\endfeather.log, shared with the
//! C# version's format closely enough to read side by side.

use std::{fs, io::Write, time::SystemTime};

const MAX_BYTES: u64 = 512 * 1024;

fn write(level: &str, message: &str) {
    let path = crate::paths::file("endfeather.log");
    if fs::metadata(&path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = fs::rename(&path, path.with_extension("log.1"));
    }
    let _ = fs::create_dir_all(crate::paths::data_dir());
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let now = humantime::format_rfc3339_seconds(SystemTime::now());
        let _ = writeln!(f, "{now} [{level}] v{} (rust) {message}", env!("CARGO_PKG_VERSION"));
    }
}

pub fn info(message: impl AsRef<str>) {
    write("info", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write("error", message.as_ref());
}
