//! Small pure helpers, ported from the C# Util class with the same rules.

/// The hash for one file in a SHA256SUMS file. Lines look like "<hex>  name"
/// (text mode) or "<hex> *name" (binary mode).
pub fn find_sha256(sums: &str, file_name: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        let Some((hash, name)) = line.split_once(char::is_whitespace) else { continue };
        let name = name.trim().trim_start_matches('*');
        if name == file_name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// A release tag becomes a folder name, so allow only plain characters.
pub fn is_safe_tag(tag: &str) -> bool {
    (1..64).contains(&tag.len())
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        && tag != "."
        && tag != ".."
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// discord.com, discordapp.com and their subdomains.
pub fn is_discord_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h); // drop any user info
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    ["discord.com", "discordapp.com"]
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_lines() {
        let h = "A".repeat(64);
        let sums = format!("{h}  Endfeather.exe\n{} *other.zip\n", "b".repeat(64));
        assert_eq!(find_sha256(&sums, "Endfeather.exe"), Some("a".repeat(64)));
        assert_eq!(find_sha256(&sums, "other.zip"), Some("b".repeat(64)));
        assert_eq!(find_sha256(&sums, "missing"), None);
        assert_eq!(find_sha256("xyz  Endfeather.exe", "Endfeather.exe"), None);
    }

    #[test]
    fn tags() {
        for ok in ["v1.2.3", "1.0", "release_7-beta"] {
            assert!(is_safe_tag(ok), "{ok}");
        }
        for bad in ["", ".", "..", "../x", "a/b", "a\\b", "v 1", &"x".repeat(64)] {
            assert!(!is_safe_tag(bad), "{bad}");
        }
    }

    #[test]
    fn discord_hosts() {
        assert!(is_discord_host("https://discord.com/app"));
        assert!(is_discord_host("https://ptb.discord.com/channels/1"));
        assert!(is_discord_host("https://cdn.discordapp.com/x.png"));
        assert!(!is_discord_host("https://discord.com.evil.net/"));
        assert!(!is_discord_host("https://evildiscord.com/"));
        assert!(!is_discord_host("https://discord.com@evil.net/"));
        assert!(!is_discord_host("http://discord.com/"));
        assert!(!is_discord_host("about:blank"));
    }
}

/// The ping count Discord puts at the start of its title: "(3) Discord | ...".
pub fn ping_count(title: &str) -> u32 {
    let Some(rest) = title.strip_prefix('(') else { return 0 };
    let Some(end) = rest.find(')') else { return 0 };
    let digits = &rest[..end];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return 0;
    }
    digits.parse().unwrap_or(0)
}

/// .NET ticks (100 ns since 0001-01-01 UTC), so the crash file is shared with the C# app.
pub fn dotnet_ticks(t: std::time::SystemTime) -> i64 {
    let unix = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i64 / 100).unwrap_or(0);
    unix + 621_355_968_000_000_000
}

const CRASH_WINDOW_TICKS: i64 = 5 * 60 * 10_000_000;
const MAX_CRASHES: usize = 3;

/// Whether to relaunch after a crash: no more than three in five minutes.
pub fn should_restart(earlier: &[i64], now: i64) -> bool {
    earlier.iter().filter(|&&t| t <= now && now - t < CRASH_WINDOW_TICKS).count() < MAX_CRASHES
}

/// Reads the earlier crash times, records this one, and answers should_restart.
pub fn record_crash(file: &std::path::Path, now: i64) -> bool {
    let earlier: Vec<i64> = std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect();
    let restart = should_restart(&earlier, now);
    let keep: Vec<String> = earlier
        .iter()
        .filter(|&&t| now - t < CRASH_WINDOW_TICKS)
        .chain(std::iter::once(&now))
        .map(|t| t.to_string())
        .collect();
    let _ = std::fs::write(file, keep.join("\r\n") + "\r\n");
    restart
}

#[cfg(test)]
mod more_tests {
    use super::*;

    #[test]
    fn pings() {
        assert_eq!(ping_count("(3) Discord | #general"), 3);
        assert_eq!(ping_count("(12) Discord"), 12);
        assert_eq!(ping_count("Discord"), 0);
        assert_eq!(ping_count("(x) Discord"), 0);
        assert_eq!(ping_count("() Discord"), 0);
        assert_eq!(ping_count("Discord (3)"), 0);
    }

    #[test]
    fn crash_guard() {
        let min = 60 * 10_000_000;
        let now = 1_000 * min;
        assert!(should_restart(&[], now));
        assert!(should_restart(&[now - min, now - 2 * min], now));
        assert!(!should_restart(&[now - min, now - 2 * min, now - 3 * min], now));
        assert!(should_restart(&[now - 6 * min, now - 7 * min, now - 8 * min], now));
        let f = std::env::temp_dir().join(format!("ef-crash-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&f);
        assert!(record_crash(&f, now));
        assert!(record_crash(&f, now + 1));
        assert!(record_crash(&f, now + 2));
        assert!(!record_crash(&f, now + 3));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn ticks_match_dotnet() {
        // 2000-01-01T00:00:00Z is 630822816000000000 ticks in .NET.
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(946_684_800);
        assert_eq!(dotnet_ticks(t), 630_822_816_000_000_000);
    }
}
