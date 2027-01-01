//! Keeps Endfeather itself up to date from its GitHub releases. A release publishes
//! a single Endfeather.exe and a SHA256SUMS file. Windows lets a running exe be
//! renamed, so an update renames the current exe aside, puts the verified new one in
//! its place and restarts. Same files and flow as AppUpdater.cs, so a C# install
//! updates itself to this one and this one to later releases.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use sha2::{Digest, Sha256};

pub const REPO: &str = "upwraps/Endfeather";
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/upwraps/Endfeather/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/upwraps/Endfeather/releases/latest";
const EXE_NAME: &str = "Endfeather.exe";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);

/// This build's version, as the C# app writes it: "2.0.0", or with a pre-release tag.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct Release {
    pub tag: String,
    pub exe_url: String,
    pub sums_url: String,
    pub page_url: String,
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag.trim_start_matches(['v', 'V'])
    }
}

/// "v1.2.3", "1.2", "2.0.0-alpha.1" -> (1, 2, 3). Up to four parts; the fourth is ignored.
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let core = tag.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    let nums: Vec<u64> = core.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    if nums.is_empty() || nums.len() > 4 {
        return None;
    }
    Some((nums[0], *nums.get(1).unwrap_or(&0), *nums.get(2).unwrap_or(&0)))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    matches!((parse_version(remote), parse_version(current)), (Some(r), Some(c)) if r > c)
}

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// Scoop owns its copy and updates it with "scoop update endfeather".
pub fn is_scoop_install() -> bool {
    exe().is_some_and(|p| p.display().to_string().to_lowercase().contains(r"\scoop\apps\"))
}

/// A build straight out of cargo's target folder (it has a CACHEDIR.TAG at its root).
pub fn is_dev_build() -> bool {
    exe().and_then(|p| p.parent()?.parent().map(|t| t.join("CACHEDIR.TAG").exists())).unwrap_or(false)
}

pub fn can_self_update() -> bool {
    !is_scoop_install() && !is_dev_build()
}

fn checked_file() -> PathBuf {
    crate::paths::file("app-update-checked.txt")
}

pub fn due_for_check() -> bool {
    let Ok(text) = std::fs::read_to_string(checked_file()) else { return true };
    match humantime::parse_rfc3339_weak(text.trim().split('.').next().unwrap_or("").trim_end_matches('Z')) {
        Ok(t) => t.elapsed().map_or(true, |e| e > CHECK_INTERVAL),
        Err(_) => true,
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("Endfeather/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// The latest release if it's newer than this build, else None. Blocking.
pub fn check() -> Result<Option<Release>, String> {
    let root: serde_json::Value =
        agent().get(LATEST_RELEASE_API).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    let _ = std::fs::create_dir_all(crate::paths::data_dir());
    let _ = std::fs::write(checked_file(), humantime::format_rfc3339_seconds(SystemTime::now()).to_string());
    let tag = root["tag_name"].as_str().unwrap_or_default().to_string();
    if !crate::util::is_safe_tag(&tag) || !is_newer(&tag, VERSION) {
        return Ok(None);
    }
    let (mut exe_url, mut sums_url) = (None, None);
    for a in root["assets"].as_array().into_iter().flatten() {
        let url = a["browser_download_url"].as_str().map(str::to_string);
        match a["name"].as_str() {
            Some(EXE_NAME) => exe_url = url,
            Some("SHA256SUMS") => sums_url = url,
            _ => {}
        }
    }
    let (Some(exe_url), Some(sums_url)) = (exe_url, sums_url) else { return Ok(None) };
    let page_url = root["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_string();
    Ok(Some(Release { tag, exe_url, sums_url, page_url }))
}

/// Downloads and verifies the new exe and swaps it in. Blocking. The running exe is
/// untouched if anything fails. The caller relaunches and quits afterwards.
pub fn install(release: &Release) -> Result<PathBuf, String> {
    let current = exe().ok_or("Unknown exe path.")?;
    let dir = current.parent().ok_or("Unknown exe folder.")?;
    let http = agent();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut http.get(&release.exe_url).call().map_err(|e| e.to_string())?.into_reader().take(64 << 20),
        &mut bytes,
    )
    .map_err(|e| e.to_string())?;
    let sums = http.get(&release.sums_url).call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    let expected = crate::util::find_sha256(&sums, EXE_NAME).ok_or("SHA256SUMS has no entry for Endfeather.exe.")?;
    if crate::util::hex(&Sha256::digest(&bytes)) != expected {
        return Err("Downloaded update failed its checksum.".into());
    }
    swap_in(&current, dir, &release.tag, &bytes)?;
    Ok(current)
}

use std::io::Read as _;

fn swap_in(current: &Path, dir: &Path, tag: &str, bytes: &[u8]) -> Result<(), String> {
    let incoming = dir.join(format!(".Endfeather-{tag}.new"));
    let old = PathBuf::from(format!("{}.old", current.display()));
    std::fs::write(&incoming, bytes).map_err(|e| e.to_string())?;
    let swap = (|| -> std::io::Result<()> {
        if old.exists() {
            std::fs::remove_file(&old)?;
        }
        std::fs::rename(current, &old)?; // allowed while running
        std::fs::rename(&incoming, current)
    })();
    if let Err(e) = swap {
        // Put things back as they were.
        if !current.exists() && old.exists() {
            let _ = std::fs::rename(&old, current);
        }
        let _ = std::fs::remove_file(&incoming);
        return Err(e.to_string());
    }
    Ok(())
}

/// Leftover from the previous update; deletable once it isn't running.
pub fn clean_up_old_exe() {
    if let Some(p) = exe() {
        let _ = std::fs::remove_file(format!("{}.old", p.display()));
    }
}

/// Records this version and returns the one before it, if this is an update.
/// last-version.txt is shared with the C# app.
pub fn take_updated_from() -> Option<String> {
    let file = crate::paths::file("last-version.txt");
    let before = std::fs::read_to_string(&file).ok().map(|s| s.trim().to_string());
    let _ = std::fs::create_dir_all(crate::paths::data_dir());
    let _ = std::fs::write(&file, VERSION);
    before.filter(|b| is_newer(VERSION, b))
}

/// Starts `exe` once this process has exited, so the single-instance lock is free.
pub fn relaunch_after_exit(exe: &Path, args: &str) {
    run_after_exit(&format!(
        "Start-Process -FilePath '{}'{}",
        ps_quote(&exe.display().to_string()),
        if args.is_empty() { String::new() } else { format!(" -ArgumentList '{}'", ps_quote(args)) }
    ));
}

/// Runs a PowerShell command, hidden, after this process exits.
pub fn run_after_exit(command: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = format!(
        "$p = Get-Process -Id {} -ErrorAction SilentlyContinue; if ($p) {{ $p.WaitForExit(15000) | Out-Null }}; {command}",
        std::process::id()
    );
    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

pub fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.8.3"), Some((1, 8, 3)));
        assert_eq!(parse_version("2.0"), Some((2, 0, 0)));
        assert_eq!(parse_version("2.0.0-alpha.1"), Some((2, 0, 0)));
        assert_eq!(parse_version("1.2.3.4"), Some((1, 2, 3)));
        assert_eq!(parse_version("v1.x"), None);
        assert_eq!(parse_version(""), None);
        assert!(is_newer("v2.0.0", "1.8.3"));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(!is_newer("v1.8.3", "1.8.3"));
        assert!(!is_newer("v1.8.3", "2.0.0-alpha.1")); // an alpha never "updates" back to 1.x
        assert!(!is_newer("garbage", "1.0.0"));
    }

    #[test]
    fn swap_replaces_and_keeps_old() {
        let dir = std::env::temp_dir().join(format!("ef-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Endfeather.exe");
        std::fs::write(&exe, b"old").unwrap();
        swap_in(&exe, &dir, "v9.9.9", b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("Endfeather.exe.old")).unwrap(), b"old");
        assert!(!dir.join(".Endfeather-v9.9.9.new").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
