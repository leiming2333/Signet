//! Command redaction for display and the audit chain (`contract.md` §10.5).
//!
//! This is not a security boundary: it reduces the blast radius of showing or
//! storing command text. Orders still must never contain real secrets, and the
//! encrypted original stays in the audit store.
//!
//! Rules:
//! - private key blocks are replaced wholesale;
//! - `password=` / `token:` style assignments lose their value;
//! - `Authorization`-style headers and `Bearer`/`Basic` credentials are replaced;
//! - credentials embedded in URLs are removed;
//! - internal IPv4 addresses are masked;
//! - long random-looking strings (>= 32 chars of base64/hex) are replaced;
//! - control characters other than `\n` and `\t` are dropped.

use std::sync::OnceLock;

use regex::Regex;

const PRIVATE_KEY: &str = "<redacted-private-key>";
const REDACTED: &str = "<redacted>";
const INTERNAL_IP: &str = "<internal-ip>";

fn private_key_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        )
        .expect("static regex")
    })
}

fn url_credentials() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"([a-zA-Z][a-zA-Z0-9+.\-]*://)[^/\s:@]+:[^/\s@]+@").expect("static regex")
    })
}

fn assignment() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(password|passwd|pwd|token|secret|api[_-]?key|access[_-]?key|auth[_-]?token|authorization)\b(\s*[:=]\s*)("[^"]*"|'[^']*'|\S+)"#,
        )
        .expect("static regex")
    })
}

fn bearer() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=\-]{8,}").expect("static regex")
    })
}

fn long_random() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        // Base64 / hex-ish runs. Path separators are excluded, so ordinary paths
        // (even long ones) are not swallowed whole.
        Regex::new(r"\b[A-Za-z0-9+=_\-]{32,}\b").expect("static regex")
    })
}

fn internal_ipv4() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r"\b(?:10\.\d{1,3}\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2[0-9]|3[01])\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3})\b",
        )
        .expect("static regex")
    })
}

/// Removes NUL and every control character except `\n` and `\t`.
pub fn strip_control_characters(input: &str) -> String {
    input
        .chars()
        .filter(|character| !character.is_control() || *character == '\n' || *character == '\t')
        .collect()
}

/// Returns the display/chain form of a command.
pub fn redact_command(input: &str) -> String {
    let cleaned = strip_control_characters(input);
    let mut output = private_key_pattern()
        .replace_all(&cleaned, PRIVATE_KEY)
        .into_owned();
    output = url_credentials()
        .replace_all(&output, format!("$1{REDACTED}@").as_str())
        .into_owned();
    // Header-style credentials first, then `name=value` assignments.
    output = bearer()
        .replace_all(&output, |captures: &regex::Captures<'_>| {
            format!("{} {REDACTED}", &captures[1])
        })
        .into_owned();
    output = assignment()
        .replace_all(&output, |captures: &regex::Captures<'_>| {
            format!("{}{}{REDACTED}", &captures[1], &captures[2])
        })
        .into_owned();
    output = long_random().replace_all(&output, REDACTED).into_owned();
    output = internal_ipv4()
        .replace_all(&output, INTERNAL_IP)
        .into_owned();
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_keys_are_removed_entirely() {
        let command = "cat <<'EOF' > id_rsa\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\nEOF";
        let redacted = redact_command(command);
        assert!(redacted.contains(PRIVATE_KEY));
        assert!(!redacted.contains("b3BlbnNzaC1rZXktdjEAAAAA"));
    }

    #[test]
    fn password_and_token_assignments_lose_their_value() {
        assert_eq!(
            redact_command("mysql -u root --password=hunter2"),
            "mysql -u root --password=<redacted>"
        );
        assert_eq!(redact_command("TOKEN: abc123"), "TOKEN: <redacted>");
        assert_eq!(
            redact_command("api_key = \"s3cr3t-value\""),
            "api_key = <redacted>"
        );
    }

    #[test]
    fn authorization_headers_and_url_credentials_are_masked() {
        let header =
            redact_command("curl -H 'Authorization: Bearer abcdefghijklmnop' https://x.test");
        assert!(!header.contains("abcdefghijklmnop"));
        assert!(!header.contains(PRIVATE_KEY));

        let url = redact_command("git clone https://user:secretpw@example.test/repo.git");
        assert!(!url.contains("secretpw"));
        assert!(url.contains("<redacted>@example.test"));
    }

    #[test]
    fn internal_addresses_are_masked() {
        assert_eq!(redact_command("ssh 192.168.1.20"), "ssh <internal-ip>");
        assert_eq!(redact_command("ping 172.20.0.5"), "ping <internal-ip>");
        // Public addresses are left alone: masking them would hide the target.
        assert_eq!(redact_command("ping 8.8.8.8"), "ping 8.8.8.8");
    }

    #[test]
    fn long_random_strings_are_masked_but_paths_survive() {
        let token = "A".repeat(40);
        assert_eq!(
            redact_command(&format!("redis-cli -a {token}")),
            "redis-cli -a <redacted>"
        );
        let path = "/var/lib/some-service/very/long/path/that/keeps/going/on";
        assert_eq!(redact_command(&format!("ls {path}")), format!("ls {path}"));
    }

    #[test]
    fn control_characters_are_dropped_but_newlines_and_tabs_survive() {
        let command = "echo\tok\nrm -rf /\u{0}\u{7}";
        assert_eq!(redact_command(command), "echo\tok\nrm -rf /");
    }

    #[test]
    fn ordinary_commands_are_unchanged() {
        assert_eq!(redact_command("ls -la /var/log"), "ls -la /var/log");
        assert_eq!(
            redact_command("systemctl status nginx"),
            "systemctl status nginx"
        );
    }
}
