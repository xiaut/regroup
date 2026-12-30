//! Configuration validation module
//!
//! This module handles validation of device configurations.

use super::{valid_device_name, Device};

/// Validate a device configuration
pub fn validate_device(device: &Device) -> Result<(), String> {
    // The name is used as a directory name (devices/<name>/) and as an SSH
    // Host pattern in ~/.ssh/config: reject path-hostile and
    // pattern-breaking characters before the name is ever used as a path.
    if !valid_device_name(device.name.as_str()) {
        return Err(format!(
            "Device name '{}' is not valid: no whitespace, control characters, '/', '\\', '*', '?', '!' and not '.' or '..'",
            device.name.as_str()
        ));
    }

    // Check for placeholder SSH public key
    if device.ssh_public_key.as_str() == "SSH-PUBLIC-KEY-PLACEHADER"
        || device.ssh_public_key.is_empty()
    {
        return Err(format!(
            "Device '{}' has a placeholder or empty SSH public key. Please ensure the SSH server is running and the key can be detected.",
            device.name.as_str()
        ));
    }

    // The SSH public key must be actual OpenSSH wire format
    // ("key_type base64 [comment]"), not just a non-empty string.
    if !crate::ssh::public_key::is_valid_public_key(device.ssh_public_key.as_str()) {
        return Err(format!(
            "Device '{}' has an invalid SSH public key: expected 'key_type base64 [comment]' in OpenSSH wire format",
            device.name.as_str()
        ));
    }

    // Validate hostname - reject localhost and other invalid names
    let name_lower = device.name.as_str().to_lowercase();
    if name_lower == "localhost"
        || name_lower == "localhost.localdomain"
        || name_lower == "127.0.0.1"
    {
        return Err(format!(
            "Device name '{}' is invalid. Hostname cannot be 'localhost' or '127.0.0.1'. Please use the actual hostname.",
            device.name.as_str()
        ));
    }

    // The default user, when declared, must be a non-empty name
    if let Some(default_user) = &device.default_user
        && default_user.trim().is_empty()
    {
        return Err(format!(
            "Device '{}' has an empty default_user",
            device.name.as_str()
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DeviceName;
    use crate::ssh::keys::{SigningPublicKeyB64, SshPublicKey};

    /// Envelope-valid ed25519 key line (blob decodes, embedded type matches).
    const VALID_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests";

    /// Build a device with the given raw name and key strings. The name is
    /// set directly (not through DeviceName::new) so tests can feed names
    /// that the constructor would accept but valid_device_name must reject.
    fn device_with(name: &str, ssh_key: &str) -> Device {
        Device {
            name: DeviceName(name.to_string()),
            ssh_public_key: SshPublicKey::from(ssh_key),
            signing_public_key: SigningPublicKeyB64::from("MCowBQYDK2VwAyEA=="),
            port: 22,
            port_explicit: false,
            default_user: None,
        }
    }

    #[test]
    fn accepts_a_well_formed_device() {
        assert!(validate_device(&device_with("laptop", VALID_KEY)).is_ok());
    }

    #[test]
    fn rejects_path_hostile_and_pattern_breaking_names() {
        for name in [
            "../evil", "a/b", "a\\b", "a b", "a\tb", ".", "..", "a*b", "a?b", "!a",
        ] {
            let err = validate_device(&device_with(name, VALID_KEY)).unwrap_err();
            assert!(
                err.contains("not valid"),
                "name {name:?} must be rejected, got: {err}"
            );
        }
    }

    #[test]
    fn rejects_malformed_ssh_public_keys() {
        for key in [
            "",
            "SSH-PUBLIC-KEY-PLACEHADER",
            "ssh-rsa AAAA",                 // blob too short for the type string
            "ssh-ed25519 !!!not-base64!!!",
            "not-a-key",
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFake extra fields here",
        ] {
            assert!(
                validate_device(&device_with("laptop", key)).is_err(),
                "key {key:?} must be rejected"
            );
        }
    }
}
