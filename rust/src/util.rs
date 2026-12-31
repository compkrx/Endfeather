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
