//! Local sshd listen-port detection
//!
//! The local device's SSH *server* port is not always 22: Termux's OpenSSH
//! build listens on 8022 by default, and any sshd can be configured with a
//! `Port` directive. The detected port is stored in the local device's own
//! device.json (so it syncs to peers and lands in their ~/.ssh/config
//! `Port` lines) and is announced in beacons; the TUI 'p' editor on the
//! localhost row remains the manual override.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Detect the port the local sshd listens on.
///
/// Sources, in order:
///
/// 1. `sshd -T` — the *effective* configuration (config files plus the
///    compiled-in default, so this also answers 8022 on Termux when no
///    `Port` is configured). Authoritative when it runs; on many systems it
///    needs root to read the host keys, so a failure is expected and simply
///    falls through to the next source.
/// 2. `Port` directives in the sshd_config files (first directive found
///    wins; `Include` and `Match` blocks are not evaluated — see
///    [`port_from_config_text`]).
/// 3. The platform's compiled-in default: 8022 on Termux, 22 upstream.
///
/// Never fails: the platform default is the last resort, so the returned
/// port is always in 1..=65535.
pub fn detect_local_sshd_port() -> u16 {
    port_from_sshd_effective()
        .or_else(port_from_config_files)
        .unwrap_or_else(default_sshd_port)
}

/// True when running under Termux (Android): Termux's OpenSSH build listens
/// on 8022 by default.
fn is_termux() -> bool {
    env::var("TERMUX_VERSION").is_ok()
        || env::var("PREFIX").is_ok_and(|p| p.contains("com.termux"))
}

/// Compiled-in sshd default port of the platform: 8022 on Termux, 22 on
/// upstream OpenSSH builds.
fn default_sshd_port() -> u16 {
    if is_termux() { 8022 } else { 22 }
}

/// sshd binary candidates: PATH, the usual sbin locations (often not in a
/// non-root PATH), and Termux's `$PREFIX/bin`.
fn sshd_binary_candidates() -> Vec<PathBuf> {
    let mut candidates = vec![PathBuf::from("sshd")];
    for dir in ["/usr/sbin", "/sbin"] {
        candidates.push(PathBuf::from(dir).join("sshd"));
    }
    if let Ok(prefix) = env::var("PREFIX") {
        candidates.push(PathBuf::from(prefix).join("bin/sshd"));
    }
    candidates
}

/// First `port` line of the effective configuration printed by `sshd -T`.
fn port_from_sshd_effective() -> Option<u16> {
    for bin in sshd_binary_candidates() {
        if let Ok(output) = Command::new(&bin).arg("-T").output()
            && output.status.success()
            && let Some(port) =
                port_from_config_text(&String::from_utf8_lossy(&output.stdout))
        {
            return Some(port);
        }
    }
    None
}

/// sshd_config locations, in order: system, Termux (`$PREFIX`), BSD/macOS.
fn sshd_config_paths() -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from("/etc/ssh/sshd_config")];
    if let Ok(prefix) = env::var("PREFIX") {
        paths.push(PathBuf::from(prefix).join("etc/ssh/sshd_config"));
    }
    paths.push(PathBuf::from("/usr/local/etc/ssh/sshd_config"));
    paths
}

/// First `Port` directive found in the existing sshd_config files.
///
/// `Include`d files and `Match` blocks are not evaluated: a `Port` inside a
/// `Match` block only applies conditionally, but taking the first directive
/// found is a good approximation here — sshd listens on every `Port`
/// directive, so the first one is as good as any to announce.
fn port_from_config_files() -> Option<u16> {
    for path in sshd_config_paths() {
        if let Ok(content) = fs::read_to_string(&path)
            && let Some(port) = port_from_config_text(&content)
        {
            return Some(port);
        }
    }
    None
}

/// First valid `Port` directive in sshd_config text (or `sshd -T` output —
/// both use one `keyword value` pair per line; keywords are
/// case-insensitive).
fn port_from_config_text(text: &str) -> Option<u16> {
    text.lines().find_map(parse_port_line)
}

/// Parse one config line for a `Port` directive: `Port 8022`, `port 22` or
/// `Port=8022` all work. Returns None for comments, other keywords, missing
/// or out-of-range values.
fn parse_port_line(line: &str) -> Option<u16> {
    let mut parts = line.trim().splitn(2, [' ', '\t', '=']);
    let keyword = parts.next()?;
    if !keyword.eq_ignore_ascii_case("port") {
        return None;
    }
    let value = parts
        .next()?
        .trim_start_matches([' ', '\t', '='])
        .split_whitespace()
        .next()?;
    let port: u16 = value.parse().ok()?;
    (1..=65535).contains(&port).then_some(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_port_line_accepts_directive_forms() {
        assert_eq!(parse_port_line("Port 8022"), Some(8022));
        assert_eq!(parse_port_line("port 22"), Some(22));
        assert_eq!(parse_port_line("  PORT\t2222  "), Some(2222));
        assert_eq!(parse_port_line("Port=8022"), Some(8022));
        assert_eq!(parse_port_line("Port = 8022"), Some(8022));
        assert_eq!(parse_port_line("Port 8022 # trailing comment"), Some(8022));
        assert_eq!(parse_port_line("Port 65535"), Some(65535));
    }

    #[test]
    fn parse_port_line_rejects_non_port_lines() {
        assert_eq!(parse_port_line("#Port 8022"), None);
        assert_eq!(parse_port_line("# Port 8022"), None);
        assert_eq!(parse_port_line(""), None);
        assert_eq!(parse_port_line("   "), None);
        assert_eq!(parse_port_line("ListenAddress 0.0.0.0"), None);
        assert_eq!(parse_port_line("Port"), None);
        assert_eq!(parse_port_line("Port abc"), None);
        assert_eq!(parse_port_line("Port 0"), None);
        assert_eq!(parse_port_line("Port 65536"), None);
        assert_eq!(parse_port_line("Port -1"), None);
    }

    #[test]
    fn config_text_takes_the_first_port_directive() {
        let text = "#Port 22\nPort 8022\nPort 2222\n";
        assert_eq!(port_from_config_text(text), Some(8022));
        assert_eq!(port_from_config_text("#Port 22\n"), None);
        assert_eq!(port_from_config_text("ListenAddress 0.0.0.0\n"), None);
        assert_eq!(port_from_config_text(""), None);
    }

    #[test]
    fn detection_always_returns_a_valid_port() {
        let port = detect_local_sshd_port();
        assert!(
            (1..=65535).contains(&port),
            "detected port {port} out of range"
        );
    }
}
