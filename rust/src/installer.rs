//! Per-user install, no admin: copies the exe to %LocalAppData%\Programs\Endfeather,
//! adds a Start menu shortcut and an entry in Settings > Apps so it can be uninstalled
//! the usual way. Running the downloaded exe without installing works too. Same
//! paths and registry entries as Installer.cs.

use std::path::PathBuf;

use windows::{
    core::{Interface, HSTRING, PWSTR},
    Win32::{
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
            Registry::{RegDeleteTreeW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ},
        },
        UI::Shell::{FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT},
    },
};

use crate::updater;

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Endfeather";

pub fn install_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    local.join("Programs").join("Endfeather")
}

pub fn installed_exe() -> PathBuf {
    install_dir().join("Endfeather.exe")
}

fn shortcut_path() -> Option<PathBuf> {
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        Some(PathBuf::from(s?).join("Endfeather.lnk"))
    }
}

pub fn running_installed_copy() -> bool {
    let (Ok(me), Ok(inst)) = (std::env::current_exe(), std::fs::canonicalize(installed_exe())) else { return false };
    std::fs::canonicalize(me).is_ok_and(|m| m == inst)
}

fn set_sz(name: &str, value: &str) {
    let v: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(v.as_ptr() as _),
            (v.len() * 2) as u32,
        );
    }
}

fn set_dword(name: &str, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            &HSTRING::from(name),
            REG_DWORD.0,
            Some(&value as *const u32 as _),
            4,
        );
    }
}

/// Installs this exe. Returns true if the caller should quit so the installed copy
/// (started here) takes over.
pub fn install() -> Result<bool, String> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = installed_exe();
    std::fs::create_dir_all(install_dir()).map_err(|e| e.to_string())?;
    let moving = !running_installed_copy();
    if moving {
        std::fs::copy(&current, &target).map_err(|e| format!("Couldn't copy to {}: {e}", target.display()))?;
    }
    create_shortcut(&shortcut_path().ok_or("Couldn't find the Start menu folder.")?, &target)?;

    let exe = target.display().to_string();
    set_sz("DisplayName", "Endfeather");
    set_sz("DisplayVersion", updater::VERSION);
    set_sz("Publisher", "Endfeather contributors");
    set_sz("DisplayIcon", &format!("\"{exe}\""));
    set_sz("InstallLocation", &install_dir().display().to_string());
    set_sz("UninstallString", &format!("\"{exe}\" --uninstall"));
    set_sz("QuietUninstallString", &format!("\"{exe}\" --uninstall --quiet"));
    set_sz("URLInfoAbout", crate::WEBSITE);
    set_dword("NoModify", 1);
    set_dword("NoRepair", 1);
    set_dword("EstimatedSize", (std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0) / 1024) as u32);

    // Point Start with Windows at the installed copy if it was on.
    if crate::win::startup_command().is_some() {
        crate::win::set_startup_command(&format!("\"{exe}\" --tray"));
    }
    if moving {
        updater::relaunch_after_exit(&target, "");
    }
    Ok(moving)
}

/// Keeps the Apps list's version in step after a self-update.
pub fn refresh_version() {
    if running_installed_copy() {
        set_sz("DisplayVersion", updater::VERSION);
        set_sz("URLInfoAbout", crate::WEBSITE);
    }
}

/// Runs for "Endfeather.exe --uninstall", from Settings > Apps or the tray.
/// quiet: no prompts, and your login and settings are kept unless purge is set.
pub fn uninstall(other_instance_running: bool, quiet: bool, purge: bool) {
    const TITLE: &str = "Uninstall Endfeather";
    if other_instance_running {
        if !quiet {
            crate::win::info_box(TITLE, "Quit Endfeather from its tray icon first, then uninstall again.");
        }
        return;
    }
    if !quiet && !crate::win::yes_no_box(TITLE, "Remove Endfeather from this PC?") {
        return;
    }
    let wipe_data = if quiet {
        purge
    } else {
        crate::win::yes_no_box(
            TITLE,
            "Also delete your Discord login, settings and the Endcord download?\n\nChoose No to keep them in case you reinstall.",
        )
    };
    if let Some(lnk) = shortcut_path() {
        let _ = std::fs::remove_file(lnk);
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
    }
    crate::win::set_startup(false);
    // This exe can't delete its own folder while running: do it once it has exited.
    let mut cmd = format!(
        "Remove-Item -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue",
        updater::ps_quote(&install_dir().display().to_string())
    );
    if wipe_data {
        cmd.push_str(&format!(
            "; Remove-Item -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue",
            updater::ps_quote(&crate::paths::data_dir().display().to_string())
        ));
    }
    updater::run_after_exit(&cmd);
    if !quiet {
        crate::win::info_box(TITLE, "Endfeather has been removed.");
    }
}

fn create_shortcut(lnk: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // already initialised is fine
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        link.SetPath(&HSTRING::from(target.as_os_str())).map_err(|e| e.to_string())?;
        if let Some(dir) = target.parent() {
            let _ = link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()));
        }
        let _ = link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0);
        let _ = link.SetDescription(&HSTRING::from("Discord with Endcord"));
        link.cast::<IPersistFile>()
            .and_then(|f| f.Save(&HSTRING::from(lnk.as_os_str()), true))
            .map_err(|e| e.to_string())
    }
}
