//! Type wrappers for SSH and signing keys
//!
//! This module provides newtype wrappers to prevent confusion between
//! different key formats and ensure type safety when passing keys around.
//!
//! # Usage
//!
//! Instead of passing raw strings for keys, use these wrapper types:
//!
//! ```rust
//! use regroup::ssh::keys::{SshPublicKey, SigningPublicKeyB64};
//!
//! let ssh_key = SshPublicKey::from("ssh-rsa AAAAB3NzaC1yc2E...");
//! let signing_key = SigningPublicKeyB64::from("c2lnbmluZy1rZXk=");
//!
//! // The wrappers keep different key formats distinct at call sites.
//! assert_eq!(ssh_key.as_str(), "ssh-rsa AAAAB3NzaC1yc2E...");
//! assert_eq!(signing_key.as_str(), "c2lnbmluZy1rZXk=");
//! ```
//!
//! This prevents bugs like the one where `get_ssh_server_fingerprint()` was used
//! instead of `get_ssh_server_public_key()`, causing devices to not find each other.

use std::fmt;

/// Wrapper for SSH server public key (full key, e.g., "ssh-rsa AAAAB3NzaC1yc2E..." or "ssh-ed25519 AAAAC3...")
///
/// This is the UNIQUE identifier for a device. Devices are identified by their SSH public key,
/// not by hostname (which can change in Termux) or IP address (which can change with network).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SshPublicKey(pub String);

impl SshPublicKey {
    /// Get the inner string
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for SshPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<String> for SshPublicKey {
    fn from(key: String) -> Self {
        Self(key)
    }
}

impl From<&str> for SshPublicKey {
    fn from(key: &str) -> Self {
        Self(key.to_string())
    }
}

/// Wrapper for SSH fingerprint (hash of the public key, e.g., SHA256:... or MD5:...)
///
/// Fingerprints are used for display and verification, but NOT for device identification.
/// Device identification MUST use the full SSH public key, not the fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SshFingerprint(pub String);

impl fmt::Display for SshFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<String> for SshFingerprint {
    fn from(fingerprint: String) -> Self {
        Self(fingerprint)
    }
}

impl From<&str> for SshFingerprint {
    fn from(fingerprint: &str) -> Self {
        Self(fingerprint.to_string())
    }
}

/// Wrapper for ed25519 signing public key in base64 format
///
/// This is used for signing beacon messages. It's separate from the SSH public key
/// which is used for device identification.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SigningPublicKeyB64(pub String);

impl SigningPublicKeyB64 {
    /// Get the inner string
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SigningPublicKeyB64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<String> for SigningPublicKeyB64 {
    fn from(key: String) -> Self {
        Self(key)
    }
}

impl From<&str> for SigningPublicKeyB64 {
    fn from(key: &str) -> Self {
        Self(key.to_string())
    }
}

/// Wrapper for ed25519 signature in base64 format
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SignatureB64(pub String);

impl SignatureB64 {
    /// Create a new signature wrapper
    pub fn new(sig: String) -> Self {
        Self(sig)
    }

    /// Get the inner string
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SignatureB64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<String> for SignatureB64 {
    fn from(sig: String) -> Self {
        Self(sig)
    }
}

impl From<&str> for SignatureB64 {
    fn from(sig: &str) -> Self {
        Self(sig.to_string())
    }
}

/// Test-only helpers: build SSH public key lines in valid OpenSSH wire
/// format (blob = string("ssh-ed25519") + string(32 key bytes)) so tests can
/// produce keys that pass `public_key::is_valid_public_key`. The `seed`
/// fills the 32 key bytes, so different seeds give different keys.
#[cfg(test)]
pub(crate) mod test_keys {
    use base64::Engine;

    pub fn ed25519(seed: u8) -> String {
        let mut blob = Vec::with_capacity(51);
        blob.extend_from_slice(&11u32.to_be_bytes());
        blob.extend_from_slice(b"ssh-ed25519");
        blob.extend_from_slice(&32u32.to_be_bytes());
        blob.extend_from_slice(&[seed; 32]);
        format!(
            "ssh-ed25519 {}",
            base64::engine::general_purpose::STANDARD.encode(&blob)
        )
    }
}
