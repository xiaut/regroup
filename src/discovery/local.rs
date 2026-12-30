//! Local identity module
//!
//! This module handles local device identification.

use std::env;
use std::net::Ipv4Addr;
use std::process::Command;
use std::sync::OnceLock;

use crate::config::Device;
use crate::discovery::net::NetworkInterface;
use crate::ssh::keys::SshPublicKey;
use crate::ssh::public_key;

/// Get a persistent identifier for Termux
/// This ensures the same identifier is used across restarts
fn get_termux_persistent_id() -> String {
    // Try to get ANDROID_ID (most reliable on Android)
    if let Ok(android_id) = env::var("ANDROID_ID")
        && !android_id.is_empty()
        && android_id != "0"
    {
        return format!("termux-{}", android_id);
    }

    // Try to get device serial
    if let Ok(serial) = Command::new("getprop").arg("ro.serialno").output()
        && serial.status.success()
    {
        let s = String::from_utf8_lossy(&serial.stdout).trim().to_string();
        if !s.is_empty() && s != "unknown" && s != "0" {
            return format!("termux-{}", s);
        }
    }

    // Try to get device model
    if let Ok(model) = env::var("ANDROID_DEVICE")
        && !model.is_empty()
    {
        // Also try to get user to make it more unique
        if let Ok(user) = env::var("USER")
            && !user.is_empty()
        {
            return format!("termux-{}-{}", model, user);
        }
        return format!("termux-{}", model);
    }

    // Fallback: use USER if available
    if let Ok(user) = env::var("USER")
        && !user.is_empty()
    {
        return format!("termux-{}", user);
    }

    // Last resort: generate a semi-persistent ID based on PREFIX path
    // The PREFIX path is relatively stable in Termux
    if let Ok(prefix) = env::var("PREFIX") {
        // Hash the prefix path to get a consistent identifier
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        prefix.hash(&mut hasher);
        let hash = hasher.finish();
        return format!("termux-{:x}", hash);
    }

    // Absolute last resort (should never happen)
    format!("termux-{}", std::process::id())
}

/// Get the local hostname
pub fn host_name() -> String {
    // Check if we're running in Termux
    let is_termux = env::var("TERMUX_VERSION").is_ok()
        || env::var("PREFIX").is_ok_and(|p| p.contains("com.termux"));

    if is_termux {
        // Try Termux-specific hostname detection
        // First try getprop (Android property system)
        if let Ok(o) = Command::new("getprop").arg("net.hostname").output()
            && o.status.success()
        {
            let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !n.is_empty() && n != "localhost" && n != "127.0.0.1" && n != "local" {
                return n;
            }
        }

        // Fallback: try /proc/sys/kernel/hostname
        if let Ok(hostname) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
            let n = hostname.trim().to_string();
            if !n.is_empty() && n != "localhost" && n != "127.0.0.1" && n != "local" {
                return n;
            }
        }

        // Fallback: use hostname command but handle Termux default
        if let Ok(o) = Command::new("hostname").output()
            && o.status.success()
        {
            let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !n.is_empty() {
                // In Termux, hostname often returns "localhost", "local", or a generic name
                // Try to get a better identifier
                if n == "localhost" || n == "127.0.0.1" || n == "local" {
                    // Try to use device model or other identifier
                    if let Ok(model) = env::var("ANDROID_DEVICE")
                        && !model.is_empty()
                    {
                        return model;
                    }
                    // Try to use a more unique identifier
                    if let Ok(user) = env::var("USER")
                        && !user.is_empty()
                    {
                        return format!("{}-termux", user);
                    }
                    return format!("termux-{}", std::process::id());
                }
                return n;
            }
        }

        // Last resort for Termux - use persistent identifier
        return get_termux_persistent_id();
    }

    // Standard hostname detection
    if let Ok(o) = Command::new("hostname").output()
        && o.status.success()
    {
        let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !n.is_empty() {
            return n;
        }
    }
    "device".to_string()
}

/// Get the name of the user running this process.
///
/// USER/LOGNAME are not reliable: they are absent in some launch contexts
/// (desktop launchers, systemd user units, cron, non-login `ssh host cmd`)
/// and can be stale after `su` without `-`. Ask the OS for the effective
/// user first (`whoami`), then fall back to the environment, and only then
/// to "unknown" — a name that must never silently reach a connection ID
/// like `unknown->user@host`.
pub fn local_user() -> String {
    if let Ok(o) = Command::new("whoami").output()
        && o.status.success()
    {
        let name = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    for var in ["USER", "LOGNAME"] {
        if let Ok(user) = env::var(var)
            && !user.is_empty()
        {
            return user;
        }
    }
    "unknown".to_string()
}

static LOCAL_PUBLIC_KEY: OnceLock<Option<SshPublicKey>> = OnceLock::new();

/// This device's SSH *server* public key — the unique device identifier —
/// detected once per process and cached (detection falls back to
/// `ssh-keyscan` on localhost, which is expensive and must not run on
/// every config load).
pub fn local_public_key() -> Option<SshPublicKey> {
    LOCAL_PUBLIC_KEY
        .get_or_init(public_key::get_ssh_server_public_key)
        .clone()
}

/// The local device's name in the shared configuration, resolved by SSH
/// public key — the unique device identifier — so a local device that
/// renamed itself (key 'n' on the localhost row) is still found under its
/// new name instead of being re-created under the hostname. Falls back to
/// the hostname when the local device is not (yet) in the configuration.
pub fn resolve_local_name(devices: &[Device]) -> String {
    if let Some(key) = local_public_key()
        && !key.is_empty()
        && let Some(d) = devices.iter().find(|d| d.ssh_public_key == key)
    {
        return d.name.as_str().to_string();
    }
    host_name()
}

/// Get the local IP address
pub fn my_ip() -> Option<String> {
    use std::net::UdpSocket;

    // Check if we're running in Termux
    let is_termux = env::var("TERMUX_VERSION").is_ok()
        || env::var("PREFIX").is_ok_and(|p| p.contains("com.termux"));

    if is_termux {
        // Termux-specific IP detection
        // Try common Termux network interfaces
        let termux_interfaces = ["wlan0", "rmnet_data", "eth0", "tun0", "lo"];

        // Try with ifconfig
        for iface in &termux_interfaces {
            if let Ok(o) = Command::new("ifconfig").arg(iface).output()
                && o.status.success()
            {
                let text = String::from_utf8_lossy(&o.stdout);
                for line in text.lines() {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    for part in &parts {
                        if let Ok(ip) = part.parse::<Ipv4Addr>()
                            && !ip.is_loopback()
                        {
                            return Some(ip.to_string());
                        }
                    }
                }
            }
        }

        // Try with ip addr
        if let Ok(o) = Command::new("ip").args(["addr", "show"]).output()
            && o.status.success()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines() {
                if line.trim().starts_with("inet ") && !line.contains("127.0.0.1") {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    for part in &parts {
                        if let Some(ip_str) = part.split('/').next()
                            && let Ok(ip) = ip_str.parse::<Ipv4Addr>()
                            && !ip.is_loopback()
                        {
                            return Some(ip.to_string());
                        }
                    }
                }
            }
        }
    }

    // "Connecting" a UDP socket sends no packet but selects the default
    // interface and reveals its source address.
    if let Ok(s) = UdpSocket::bind("0.0.0.0:0")
        && s.connect("1.1.1.1:80").is_ok()
        && let Ok(a) = s.local_addr()
    {
        let ip = a.ip().to_string();
        if ip.parse::<Ipv4Addr>().is_ok() {
            return Some(ip);
        }
    }
    // Fallback: ask the kernel via "ip route get".
    if let Ok(o) = Command::new("ip")
        .args(["route", "get", "1.1.1.1"])
        .output()
        && o.status.success()
    {
        let words: Vec<String> = String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        for (i, w) in words.iter().enumerate() {
            if *w == "src" && i + 1 < words.len() {
                return Some(words[i + 1].to_string());
            }
        }
    }
    None
}

/// Get all local IPv4 interfaces with their broadcast addresses
/// Returns a vector of NetworkInterface structs
pub fn get_local_interfaces() -> Vec<NetworkInterface> {
    let mut interfaces = Vec::new();

    // Method 1: Try with `ip addr` (Linux)
    if let Ok(output) = Command::new("ip")
        .args(["-o", "addr", "show", "up"])
        .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 {
                let addr_part = parts[3];
                if let Some(ip_str) = addr_part.split('/').next()
                    && let Ok(ip) = ip_str.parse::<Ipv4Addr>()
                {
                    // Skip loopback
                    if ip.is_loopback() {
                        continue;
                    }
                    // Calculate broadcast address for the /24 subnet
                    let octets = ip.octets();
                    let broadcast = format!("{}.{}.{}.255", octets[0], octets[1], octets[2]);
                    let ip_string = ip.to_string();
                    // Only add if not already present
                    if !interfaces
                        .iter()
                        .any(|existing: &NetworkInterface| existing.ip == ip_string)
                    {
                        interfaces.push(NetworkInterface {
                            ip: ip_string,
                            broadcast,
                        });
                    }
                }
            }
        }
    }

    // Method 2: Fallback with `ifconfig` (Mac, BSD, etc.)
    if interfaces.is_empty()
        && let Ok(output) = Command::new("ifconfig").output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.contains("inet ")
                && !trimmed.contains("127.0.0.1")
                && !trimmed.contains("::1")
            {
                let parts: Vec<&str> = trimmed.split_whitespace().collect();
                for part in &parts {
                    if let Ok(ip) = part.parse::<Ipv4Addr>() {
                        // Skip loopback
                        if ip.is_loopback() {
                            continue;
                        }
                        let octets = ip.octets();
                        let broadcast = format!("{}.{}.{}.255", octets[0], octets[1], octets[2]);
                        let ip_string = ip.to_string();
                        if !interfaces
                            .iter()
                            .any(|existing: &NetworkInterface| existing.ip == ip_string)
                        {
                            interfaces.push(NetworkInterface {
                                ip: ip_string,
                                broadcast,
                            });
                        }
                        break;
                    }
                }
            }
        }
    }

    // Method 3: Pure Rust fallback - try to discover interfaces
    if interfaces.is_empty() {
        // Try to get at least the default interface
        if let Some(ip) = my_ip()
            && let Ok(ipv4) = ip.parse::<Ipv4Addr>()
        {
            let octets = ipv4.octets();
            let broadcast = format!("{}.{}.{}.255", octets[0], octets[1], octets[2]);
            interfaces.push(NetworkInterface { ip, broadcast });
        }
    }

    interfaces
}

#[cfg(test)]
mod tests {
    use super::local_user;

    #[test]
    fn local_user_resolves_a_real_name() {
        let name = local_user();
        assert!(!name.is_empty());
        assert!(!name.chars().any(char::is_whitespace));
        // The whole point of the OS-level lookup: never the silent fallback
        // leaking into a connection ID like `unknown->user@host`.
        assert_ne!(name, "unknown");
    }
}
