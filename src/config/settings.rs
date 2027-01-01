//! Global settings module
//!
//! This module handles loading and saving global configuration settings.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::Value;

use super::GLOBAL_CONFIG_FILE;
use super::GlobalSettings;
use super::json_helpers::number_field;

/// Default global settings
pub fn default_global_settings() -> GlobalSettings {
    GlobalSettings {
        udp_port: 4242u16,
        wait_secs: 10u64,
    }
}

/// Load global settings from settings.json
pub fn load_global_settings(config_dir: &Path) -> GlobalSettings {
    let settings_path = config_dir.join(GLOBAL_CONFIG_FILE);

    let defaults = default_global_settings();

    if !settings_path.exists() {
        return defaults;
    }

    let text = match fs::read_to_string(&settings_path) {
        Ok(t) => t,
        Err(_) => return defaults,
    };

    let root: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return defaults,
    };

    let obj = match root.as_object() {
        Some(o) => o,
        None => return defaults,
    };

    let udp_port = number_field(obj, "udp_port", 4242, 1, 65535).unwrap_or(4242) as u16;
    let wait_secs = number_field(obj, "wait_secs", 10, 1, 3600).unwrap_or(10);

    GlobalSettings {
        udp_port,
        wait_secs,
    }
}

/// Save global settings to settings.json (local-only, outside the git
/// repository, never synced). Used at load time for the defaults and by
/// the TUI settings editor ('p' on the main menu) for user changes.
pub fn save_global_settings(config_dir: &Path, settings: &GlobalSettings) -> io::Result<()> {
    let settings_path = config_dir.join(GLOBAL_CONFIG_FILE);
    let value = serde_json::json!({
        "udp_port": settings.udp_port,
        "wait_secs": settings.wait_secs,
    });

    super::write_private_file(&settings_path, serde_json::to_string_pretty(&value)?)?;
    Ok(())
}

/// Save default global settings
pub fn save_default_global_settings(config_dir: &Path) -> io::Result<()> {
    save_global_settings(config_dir, &default_global_settings())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_global_settings_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "regroup-settings-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");

        // Defaults when the file is absent.
        assert_eq!(load_global_settings(&dir).udp_port, 4242);
        assert_eq!(load_global_settings(&dir).wait_secs, 10);

        let settings = GlobalSettings {
            udp_port: 4243,
            wait_secs: 30,
        };
        save_global_settings(&dir, &settings).expect("save must succeed");
        let loaded = load_global_settings(&dir);
        assert_eq!(loaded.udp_port, 4243);
        assert_eq!(loaded.wait_secs, 30);

        // save_default_global_settings writes the defaults back.
        save_default_global_settings(&dir).unwrap();
        let loaded = load_global_settings(&dir);
        assert_eq!(loaded.udp_port, 4242);
        assert_eq!(loaded.wait_secs, 10);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_global_settings_sets_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "regroup-settings-permissions-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join(GLOBAL_CONFIG_FILE);
        fs::write(&path, "{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        save_global_settings(&dir, &default_global_settings()).expect("save must succeed");

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "settings files must be owner-only");
        let _ = fs::remove_dir_all(&dir);
    }
}
