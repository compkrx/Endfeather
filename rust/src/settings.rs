//! settings.json, shared with the C# version. Keys this version doesn't use yet are
//! kept as they are when it saves.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub reduce_motion: bool,
    pub block_telemetry: bool,
    pub hide_quests: bool,
    pub channel: String,
    pub zoom: f64,
    pub close_to_tray: bool,
    pub dev_tools: bool,
    pub hardware_acceleration: bool,
    pub proxy: String,
    /// Everything else in the file, written back untouched.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            reduce_motion: true,
            block_telemetry: true,
            hide_quests: false,
            channel: "stable".into(),
            zoom: 1.0,
            close_to_tray: true,
            dev_tools: false,
            hardware_acceleration: true,
            proxy: String::new(),
            other: Map::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Settings = fs::read_to_string(crate::paths::file("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.normalise();
        s
    }

    pub fn save(&self) {
        let path = crate::paths::file("settings.json");
        let tmp = path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::create_dir_all(crate::paths::data_dir());
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
        }
    }

    fn normalise(&mut self) {
        if !matches!(self.channel.as_str(), "stable" | "ptb" | "canary") {
            self.channel = "stable".into();
        }
        if !(0.25..=5.0).contains(&self.zoom) {
            self.zoom = 1.0;
        }
    }

    pub fn start_url(&self) -> &'static str {
        match self.channel.as_str() {
            "ptb" => "https://ptb.discord.com/app",
            "canary" => "https://canary.discord.com/app",
            _ => "https://discord.com/app",
        }
    }

    /// Same rule as the C# version: a scheme, then host and port characters only.
    pub fn safe_proxy(&self) -> Option<&str> {
        let p = self.proxy.trim();
        let (scheme, rest) = p.split_once("://")?;
        let scheme_ok = matches!(scheme, "http" | "https" | "socks4" | "socks5");
        let rest_ok = !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c));
        (scheme_ok && rest_ok).then_some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_unknown_keys() {
        let s: Settings = serde_json::from_str(r#"{"Channel":"ptb","MuteHotkey":"F14"}"#).unwrap();
        assert_eq!(s.channel, "ptb");
        let back = serde_json::to_string(&s).unwrap();
        assert!(back.contains(r#""MuteHotkey":"F14""#));
    }

    #[test]
    fn bad_values_fall_back() {
        let mut s: Settings = serde_json::from_str(r#"{"Channel":"evil","Zoom":99}"#).unwrap();
        s.normalise();
        assert_eq!(s.start_url(), "https://discord.com/app");
        assert_eq!(s.zoom, 1.0);
    }

    #[test]
    fn proxy_rule() {
        let mut s = Settings::default();
        for (p, ok) in [
            ("socks5://127.0.0.1:1080", true),
            ("http://proxy.local:8080", true),
            ("http://a b", false),
            ("ftp://x", false),
            ("http://x --remote-debugging-port=1", false),
            ("", false),
        ] {
            s.proxy = p.into();
            assert_eq!(s.safe_proxy().is_some(), ok, "{p}");
        }
    }
}
