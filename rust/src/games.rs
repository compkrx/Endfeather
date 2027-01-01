//! Spots running games the way the desktop client does: by matching process exe
//! paths against Discord's public list of detectable applications. A match is
//! reported as a plain "Playing <game>" activity through the Rich Presence bridge.
//! Only exe paths are read, nothing is sent anywhere, and the list is fetched from
//! discord.com at most once a week. Ported from GameDetector.cs; the cached index
//! file is shared with it.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::EnumProcesses,
            Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    },
};

use crate::rpc::Reporter;

const LIST_URL: &str = "https://discord.com/api/v9/applications/detectable";
const REFRESH_AFTER: Duration = Duration::from_secs(7 * 24 * 3600);
const SCAN_EVERY: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
}

/// exe file name -> candidate (path suffix, app) pairs, longest suffix first.
#[derive(Default)]
pub struct Index {
    pub by_file: HashMap<String, Vec<(String, App)>>,
    pub app_count: usize,
}

pub fn normalise_path(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

pub fn find<'a>(exe_path: &str, index: &'a Index) -> Option<&'a App> {
    let norm = normalise_path(exe_path);
    let file = norm.rsplit('/').next().unwrap_or(&norm);
    // Longest suffix first, so "_retail_/wow.exe" beats a bare "wow.exe".
    index.by_file.get(file)?.iter().find_map(|(suffix, app)| {
        (norm == *suffix || norm.ends_with(&format!("/{suffix}"))).then_some(app)
    })
}

/// Builds the index from the detectable list's JSON. Keeps Windows, non-launcher
/// exes; drops a bare exe name that more than one app claims (game.exe and the like).
pub fn build_index(list: &Value) -> Index {
    let mut entries: Vec<(String, App)> = Vec::new();
    let mut bare_owners: HashMap<String, HashSet<String>> = HashMap::new();
    let mut apps = 0;
    for a in list.as_array().into_iter().flatten() {
        let Some(exes) = a["executables"].as_array() else { continue };
        let (Some(id), Some(name)) = (a["id"].as_str(), a["name"].as_str()) else { continue };
        let app = App { id: id.into(), name: name.into() };
        let mut any = false;
        for e in exes {
            if e.get("os").is_some_and(|os| os != "win32") || e["is_launcher"] == true {
                continue;
            }
            let Some(exe) = e["name"].as_str().map(str::trim) else { continue };
            if exe.is_empty() || exe.starts_with('>') {
                continue;
            }
            let suffix = normalise_path(exe).trim_start_matches('/').to_string();
            if !suffix.ends_with(".exe") {
                continue;
            }
            if !suffix.contains('/') {
                bare_owners.entry(suffix.clone()).or_default().insert(id.into());
            }
            entries.push((suffix, app.clone()));
            any = true;
        }
        if any {
            apps += 1;
        }
    }
    let mut index = Index { app_count: apps, ..Default::default() };
    for (suffix, app) in entries {
        if !suffix.contains('/') && bare_owners[&suffix].len() > 1 {
            continue; // ambiguous
        }
        let file = suffix.rsplit('/').next().unwrap_or(&suffix).to_string();
        let list = index.by_file.entry(file).or_default();
        if !list.iter().any(|(s, a)| *s == suffix && a.id == app.id) {
            list.push((suffix, app));
        }
    }
    for l in index.by_file.values_mut() {
        l.sort_by(|x, y| y.0.len().cmp(&x.0.len()));
    }
    index
}

// ---- cache: { "file.exe": [["suffix", "id", "name"], ...], ... } ----

fn index_file() -> std::path::PathBuf {
    crate::paths::file("detectable-index.json")
}

fn save_index(index: &Index) {
    let mut root = serde_json::Map::new();
    for (file, list) in &index.by_file {
        root.insert(file.clone(), list.iter().map(|(s, a)| json!([s, a.id, a.name])).collect());
    }
    let path = index_file();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, Value::Object(root).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn read_index() -> Option<Index> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(index_file()).ok()?).ok()?;
    let mut index = Index::default();
    let mut ids = HashSet::new();
    for (file, list) in v.as_object()? {
        let entries: Vec<(String, App)> = list
            .as_array()?
            .iter()
            .filter_map(|e| {
                let app = App { id: e[1].as_str()?.into(), name: e[2].as_str()?.into() };
                ids.insert(app.id.clone());
                Some((e[0].as_str()?.to_string(), app))
            })
            .collect();
        index.by_file.insert(file.clone(), entries);
    }
    index.app_count = ids.len();
    Some(index)
}

fn load_index() -> Option<Index> {
    let fresh = std::fs::metadata(index_file())
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().unwrap_or(Duration::MAX) < REFRESH_AFTER);
    if !fresh {
        let fetched = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("Endfeather/", env!("CARGO_PKG_VERSION")))
            .build()
            .get(LIST_URL)
            .call()
            .ok()
            .and_then(|r| r.into_json::<Value>().ok());
        if let Some(list) = fetched {
            let built = build_index(&list);
            save_index(&built);
            return Some(built);
        }
        // Offline: use the stale copy, if any.
    }
    read_index()
}

// ---- process paths, without opening full handles ----

fn process_paths() -> Vec<(u32, String)> {
    let mut pids = vec![0u32; 4096];
    let mut needed = 0u32;
    unsafe {
        if EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut needed).is_err() {
            return Vec::new();
        }
    }
    pids.truncate(needed as usize / 4);
    pids.into_iter()
        .filter(|&pid| pid > 4)
        .filter_map(|pid| unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size).is_ok();
            let _ = CloseHandle(h);
            ok.then(|| (pid, String::from_utf16_lossy(&buf[..size as usize])))
        })
        .collect()
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub struct GameDetector {
    stop: Arc<AtomicBool>,
    running: Arc<Mutex<HashMap<String, u32>>>,
    report: Reporter,
}

impl GameDetector {
    pub fn start(report: Reporter) -> GameDetector {
        let stop = Arc::new(AtomicBool::new(false));
        let running = Arc::new(Mutex::new(HashMap::new()));
        let (s, r, rep) = (stop.clone(), running.clone(), report.clone());
        std::thread::spawn(move || {
            // No list (offline on first run): detection stays off until next launch.
            let Some(index) = load_index() else { return };
            crate::log::info(format!("Game detection: {} games known", index.app_count));
            while !s.load(Ordering::SeqCst) {
                scan(&index, &r, &rep, &s);
                // Sleep in short steps so turning it off is quick.
                for _ in 0..(SCAN_EVERY.as_millis() / 250) {
                    if s.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        });
        GameDetector { stop, running, report }
    }
}

fn scan(index: &Index, running: &Mutex<HashMap<String, u32>>, report: &Reporter, stop: &AtomicBool) {
    let mut seen: HashMap<String, (App, u32)> = HashMap::new();
    for (pid, path) in process_paths() {
        if let Some(app) = find(&path, index) {
            seen.entry(app.id.clone()).or_insert_with(|| (app.clone(), pid));
        }
    }
    let mut running = running.lock().unwrap();
    if stop.load(Ordering::SeqCst) {
        return;
    }
    for (id, (app, pid)) in &seen {
        if running.contains_key(id) {
            continue;
        }
        running.insert(id.clone(), *pid);
        let activity = json!({
            "application_id": id,
            "name": app.name,
            "type": 0,
            "timestamps": { "start": now_ms() },
            "flags": 0,
        });
        report.report(&format!("detect-{id}"), Some(&activity), Some(*pid as i64));
    }
    let gone: Vec<String> = running.keys().filter(|k| !seen.contains_key(*k)).cloned().collect();
    for id in gone {
        let pid = running.remove(&id);
        report.report(&format!("detect-{id}"), None, pid.map(|p| p as i64));
    }
}

impl Drop for GameDetector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for (id, pid) in self.running.lock().unwrap().drain() {
            self.report.report(&format!("detect-{id}"), None, Some(pid as i64));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[
      {"id":"1","name":"Overwatch","executables":[{"os":"win32","name":"overwatch.exe","is_launcher":false}]},
      {"id":"2","name":"World of Warcraft","executables":[{"os":"win32","name":"_retail_/wow.exe"},{"os":"darwin","name":"wow.app"}]},
      {"id":"3","name":"Indie A","executables":[{"os":"win32","name":"game.exe"}]},
      {"id":"4","name":"Indie B","executables":[{"os":"win32","name":"game.exe"}]},
      {"id":"5","name":"Some Launcher","executables":[{"os":"win32","name":"launch.exe","is_launcher":true}]},
      {"id":"6","name":"Pathy","executables":[{"os":"win32","name":"Pathy\\Bin\\Pathy.EXE"}]},
      {"id":"7","name":"No exes"}
    ]"#;

    fn index() -> Index {
        build_index(&serde_json::from_str(LIST).unwrap())
    }

    #[test]
    fn matches() {
        let i = index();
        let id = |p: &str| find(p, &i).map(|a| a.id.clone());
        assert_eq!(id(r"C:\Games\Overwatch\_retail_\Overwatch.exe").as_deref(), Some("1"));
        assert_eq!(id(r"D:\WoW\_retail_\Wow.exe").as_deref(), Some("2"));
        assert_eq!(id(r"C:\Steam\steamapps\common\Pathy\bin\pathy.exe").as_deref(), Some("6"));
    }

    #[test]
    fn does_not_match() {
        let i = index();
        for p in [
            r"D:\WoW\_classic_\Wow.exe",   // suffix doesn't fit
            r"C:\Indie\game.exe",          // ambiguous bare name, dropped
            r"C:\Launchers\launch.exe",    // launcher, skipped
            r"C:\Other\notoverwatch.exe",
            r"C:\Other\pathy.exe",         // needs pathy\bin\ before it
        ] {
            assert!(find(p, &i).is_none(), "{p}");
        }
    }

    #[test]
    fn counts_apps_with_windows_game_exes() {
        assert_eq!(index().app_count, 5); // 5 is launcher-only
    }

    #[test]
    fn sees_own_process() {
        let me = std::env::current_exe().unwrap().display().to_string().to_lowercase();
        assert!(process_paths().iter().any(|(_, p)| p.to_lowercase() == me));
    }
}
