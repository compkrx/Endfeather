//! Endcord (https://endcord.com) ships its browser build as a Chromium extension,
//! EndcordWeb.zip, on its GitHub releases. Endfeather downloads it, checks it against
//! the release's SHA256SUMS, unpacks it under the data folder and registers it with the
//! WebView2 profile. Same files and layout as the C# version.

use std::{
    fs,
    io::{Cursor, Read},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, SystemTime},
};

use sha2::{Digest, Sha256};
use webview2_com::{
    take_pwstr, wait_with_pump, BrowserExtensionEnableCompletedHandler,
    BrowserExtensionRemoveCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PWSTR};

use crate::util::{find_sha256, hex, is_safe_tag};

const LATEST_RELEASE_API: &str = "https://api.github.com/repos/Endcord/Endcord/releases/latest";
const ASSET: &str = "EndcordWeb.zip";
const SUMS: &str = "SHA256SUMS";
const EXTENSION_NAME: &str = "Endcord Web"; // "name" in the extension's manifest.json
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

fn root() -> PathBuf {
    crate::paths::file("Endcord")
}
fn current_file() -> PathBuf {
    root().join("current.txt")
}
fn loaded_file() -> PathBuf {
    root().join("loaded.txt")
}
fn checked_file() -> PathBuf {
    root().join("checked.txt")
}
fn disabled_file() -> PathBuf {
    root().join("disabled")
}
fn dir_for(tag: &str) -> PathBuf {
    root().join(tag)
}

pub fn enabled() -> bool {
    !disabled_file().exists()
}

pub fn set_enabled(on: bool) {
    let _ = fs::create_dir_all(root());
    if on {
        let _ = fs::remove_file(disabled_file());
    } else {
        let _ = fs::write(disabled_file(), "");
    }
}

/// The unpacked version in use, or None if none has been downloaded yet.
pub fn current_tag() -> Option<String> {
    let tag = fs::read_to_string(current_file()).ok()?.trim().to_string();
    (is_safe_tag(&tag) && dir_for(&tag).join("manifest.json").is_file()).then_some(tag)
}

pub fn due_for_check() -> bool {
    let Ok(text) = fs::read_to_string(checked_file()) else { return true };
    match humantime::parse_rfc3339_weak(text.trim()) {
        Ok(last) => SystemTime::now().duration_since(last).map_or(true, |d| d > CHECK_INTERVAL),
        Err(_) => true,
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent("Endfeather")
        .timeout(Duration::from_secs(60))
        .build()
}

/// Fetches the latest release if it's newer than the copy in use. Returns the new tag,
/// or None when already up to date. Runs on a background thread.
pub fn update() -> Result<Option<String>, String> {
    fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let http = agent();
    let release: serde_json::Value = http
        .get(LATEST_RELEASE_API)
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;
    let tag = release["tag_name"].as_str().unwrap_or_default().to_string();
    if !is_safe_tag(&tag) {
        return Err(format!("unexpected release tag '{tag}'"));
    }
    let _ = fs::write(checked_file(), humantime::format_rfc3339_seconds(SystemTime::now()).to_string());
    if current_tag().as_deref() == Some(tag.as_str()) {
        return Ok(None);
    }

    let asset_url = |name: &str| {
        release["assets"].as_array().and_then(|a| {
            a.iter()
                .find(|x| x["name"] == name)
                .and_then(|x| x["browser_download_url"].as_str().map(String::from))
        })
    };
    let (Some(zip_url), Some(sums_url)) = (asset_url(ASSET), asset_url(SUMS)) else {
        return Err(format!("release {tag} has no {ASSET} or {SUMS}"));
    };

    let mut zip = Vec::new();
    http.get(&zip_url)
        .call()
        .map_err(|e| e.to_string())?
        .into_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut zip)
        .map_err(|e| e.to_string())?;
    let sums = http.get(&sums_url).call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;

    let expected = find_sha256(&sums, ASSET).ok_or(format!("{SUMS} has no entry for {ASSET}"))?;
    if hex(&Sha256::digest(&zip)) != expected {
        return Err(format!("{ASSET} checksum mismatch"));
    }

    // Unpack beside the final folder, then swap in, so a half-written copy is never used.
    let staging = root().join(format!("{tag}.partial"));
    let _ = fs::remove_dir_all(&staging);
    extract(&zip, &staging)?;
    if !staging.join("manifest.json").is_file() {
        return Err(format!("{ASSET} has no manifest.json"));
    }
    let final_dir = dir_for(&tag);
    let _ = fs::remove_dir_all(&final_dir);
    fs::rename(&staging, &final_dir).map_err(|e| e.to_string())?;
    fs::write(current_file(), &tag).map_err(|e| e.to_string())?;
    Ok(Some(tag))
}

/// Unzips, refusing any entry that would land outside `dest`.
fn extract(zip: &[u8], dest: &std::path::Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else {
            return Err(format!("unsafe path in zip: {}", entry.name()));
        };
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut f = fs::File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Leaves the profile holding exactly one Endcord extension, the current copy, enabled
/// or not per the toggle. Runs on the UI thread; takes effect on the next navigation.
pub fn sync(webview: &ICoreWebView2) -> windows::core::Result<()> {
    unsafe {
        let profile = webview.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile7>()?;
        let tag = current_tag();
        let loaded = fs::read_to_string(loaded_file()).ok().map(|s| s.trim().to_string());

        let (tx, rx) = mpsc::channel();
        profile.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
            move |result, list| {
                let _ = tx.send(result.map(|_| list));
                Ok(())
            },
        )))?;
        let list = wait(rx)??;

        let mut ours: Option<ICoreWebView2BrowserExtension> = None;
        if let Some(list) = list {
            let mut count = 0u32;
            list.Count(&mut count)?;
            for i in 0..count {
                let ext = list.GetValueAtIndex(i)?;
                let mut p = PWSTR::null();
                ext.Name(&mut p)?;
                if take_pwstr(p) != EXTENSION_NAME {
                    continue;
                }
                let mut p = PWSTR::null();
                ext.Id(&mut p)?;
                let id = take_pwstr(p);
                if ours.is_none()
                    && tag.is_some()
                    && loaded.as_deref() == Some(&format!("{}|{id}", tag.as_deref().unwrap_or("")))
                {
                    ours = Some(ext);
                    continue;
                }
                // An older version, or a stray duplicate.
                let (tx, rx) = mpsc::channel();
                ext.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |r| {
                    let _ = tx.send(r);
                    Ok(())
                })))?;
                let _ = wait(rx)?;
            }
        }

        if ours.is_none() {
            if let Some(tag) = &tag {
                let (tx, rx) = mpsc::channel();
                profile.AddBrowserExtension(
                    &HSTRING::from(dir_for(tag).as_path()),
                    &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |r, ext| {
                        let _ = tx.send(r.map(|_| ext));
                        Ok(())
                    })),
                )?;
                if let Some(ext) = wait(rx)?? {
                    let mut p = PWSTR::null();
                    ext.Id(&mut p)?;
                    let _ = fs::write(loaded_file(), format!("{tag}|{}", take_pwstr(p)));
                    ours = Some(ext);
                }
            }
        }

        if let Some(ext) = &ours {
            let mut on = BOOL::default();
            ext.IsEnabled(&mut on)?;
            let want = enabled();
            if on.as_bool() != want {
                let (tx, rx) = mpsc::channel();
                ext.Enable(
                    want,
                    &BrowserExtensionEnableCompletedHandler::create(Box::new(move |r| {
                        let _ = tx.send(r);
                        Ok(())
                    })),
                )?;
                wait(rx)??;
            }
        }

        // Old unpacked versions are no longer registered, so their folders can go.
        if let Ok(entries) = fs::read_dir(root()) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if e.path().is_dir() && Some(&name) != tag.as_ref() {
                    let _ = fs::remove_dir_all(e.path());
                }
            }
        }
        Ok(())
    }
}

fn wait<T>(rx: mpsc::Receiver<T>) -> windows::core::Result<T> {
    wait_with_pump(rx).map_err(|e| match e {
        webview2_com::Error::WindowsError(e) => e,
        other => windows::core::Error::new(windows::core::HRESULT(-1), format!("{other:?}")),
    })
}
