//! Where Endfeather keeps its files. The same folder as the C# version, so the
//! Discord login, settings and Endcord copy carry over between the two.

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Endfeather")
}

pub fn file(name: &str) -> PathBuf {
    data_dir().join(name)
}
