//! SSH configuration module for regroup
//!
//! This module handles the generation and updating of SSH configuration files.

use std::fs;
use std::io;
use std::path::Path;

// ============================================================
// ~/.ssh/config
// ============================================================

/// Read the ssh config file. A missing file reads as empty (first run,
/// before regroup wrote any block); any other read error (permissions,
/// I/O) is propagated instead of being silently treated as an empty file.
fn read_config(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(content),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("cannot read {}: {}", path.display(), e),
        )),
    }
}

/// Replaces ONLY the "Host <name>" block; all other blocks are preserved
/// (e.g. github.com). Idempotent: running it twice yields the same file.
///
/// The block carries `HostName` (and `Port` when `port_explicit`), plus the
/// credentials of the local user's outgoing connections to this device when
/// known: one `User` line (ssh uses the first `User` value it finds) and one
/// `IdentityFile` line per connection. `IdentitiesOnly yes` is always set:
/// without it ssh also offers the agent's and the default ~/.ssh keys, and
/// each extra publickey attempt counts against the server's MaxAuthTries —
/// with enough keys the server disconnects ("Too many authentication
/// failures") before ssh ever prompts for a password, e.g. on a fresh
/// machine where the regroup key is not installed yet. With IdentitiesOnly
/// only the IdentityFile keys above are offered: once a key is installed,
/// git sync over `user@device` no longer prompts for a password; before
/// that, auth tries remain for the password fallback.
pub fn update_block(
    path: &Path,
    name: &str,
    ip: &str,
    port: u16,
    port_explicit: bool,
    user: Option<&str>,
    identity_files: &[String],
) -> io::Result<()> {
    let old = read_config(path)?;
    let mut kept = String::new();
    let mut in_block = false;
    for line in old.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if !words.is_empty() && words[0] == "Host" {
            in_block = false;
            if words[1..].contains(&name) {
                in_block = true;
                continue;
            }
        }
        if in_block {
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    let body = kept.trim_end();
    let mut out = String::new();
    if !body.is_empty() {
        out.push_str(body);
        out.push_str("\n\n");
    }
    out.push_str(&format!("Host {}\n    HostName {}\n", name, ip));
    if port_explicit {
        out.push_str(&format!("    Port {}\n", port));
    }
    if let Some(user) = user {
        out.push_str(&format!("    User {}\n", user));
    }
    for identity_file in identity_files {
        out.push_str(&format!("    IdentityFile {}\n", identity_file));
    }
    // Offer only the IdentityFile keys above — never the agent's or the
    // default ~/.ssh keys — so the server's MaxAuthTries is not spent on
    // unrelated keys before the password prompt.
    out.push_str("    IdentitiesOnly yes\n");
    fs::write(path, out)
}

/// Remove the "Host <name>" block from ~/.ssh/config. All other blocks are
/// preserved. Returns true when a block was found and removed.
///
/// Safe: a device can only be accepted under a name that was not already
/// used by an existing block (see device_name_taken), so a block bearing a
/// known device's name was necessarily written by regroup.
pub fn remove_block(path: &Path, name: &str) -> io::Result<bool> {
    let old = read_config(path)?;
    let mut kept = String::new();
    let mut in_block = false;
    let mut found = false;
    for line in old.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if !words.is_empty() && words[0] == "Host" {
            in_block = words[1..].contains(&name);
            if in_block {
                found = true;
                continue;
            }
        }
        if in_block {
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    if found {
        let out = format!("{}\n", kept.trim_end());
        fs::write(path, out)?;
    }
    Ok(found)
}

/// Whether any `Host` line in `content` carries `name` without also
/// carrying `except`: i.e. `name` is already used as a pattern by a block
/// other than the one being renamed. Used to refuse a rename that would
/// merge two blocks into one `Host` line's pattern list.
pub fn has_foreign_host(ssh_content: &str, name: &str, except: &str) -> bool {
    ssh_content.lines().any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        !words.is_empty()
            && words[0] == "Host"
            && words[1..].contains(&name)
            && !words[1..].contains(&except)
    })
}

/// Rename the `Host <old>` alias to `Host <new>` in ~/.ssh/config: the
/// token is replaced inside the pattern list of every `Host` line that
/// carries it, so the block body (HostName, Port, User, ...) and any other
/// patterns on the line are preserved. Returns true when a `Host` line
/// with `old` was found and rewritten.
///
/// Used when the local device is renamed: its ~/.ssh/config alias (if the
/// user keeps one for the device itself) must follow the new name.
pub fn rename_block(path: &Path, old: &str, new: &str) -> io::Result<bool> {
    let content = read_config(path)?;
    let mut out = String::new();
    let mut found = false;
    for line in content.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if !words.is_empty() && words[0] == "Host" && words[1..].contains(&old) {
            found = true;
            let indent = &line[..line.len() - line.trim_start().len()];
            let renamed: Vec<String> = words
                .iter()
                .map(|w| if *w == old { new.to_string() } else { w.to_string() })
                .collect();
            out.push_str(indent);
            out.push_str(&renamed.join(" "));
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if found {
        fs::write(path, out)?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("regroup-ssh-cfg-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config");
        (dir, path)
    }

    #[test]
    fn update_block_writes_user_and_identity_files() {
        let (dir, path) = test_config("update-creds");
        fs::write(&path, "Host keep\n    HostName 1.1.1.1\n").unwrap();

        let keys = vec![
            "/home/alice/.ssh/id_regroup_alice@laptop".to_string(),
            "/home/alice/.ssh/id_regroup_alice@laptop".to_string(), // duplicate
        ];
        let keys: Vec<String> = {
            let mut k = keys;
            k.sort();
            k.dedup();
            k
        };
        update_block(&path, "laptop", "2.2.2.2", 2222, true, Some("bob"), &keys).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("Host keep"), "unrelated block kept");
        assert_eq!(
            content,
            "Host keep\n    HostName 1.1.1.1\n\nHost laptop\n    HostName 2.2.2.2\n    Port 2222\n    User bob\n    IdentityFile /home/alice/.ssh/id_regroup_alice@laptop\n    IdentitiesOnly yes\n"
        );

        // Idempotent: running it again yields the same file.
        update_block(&path, "laptop", "2.2.2.2", 2222, true, Some("bob"), &keys).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), content);

        // A second update without credentials drops the credential lines
        // (e.g. after the last connection to the device was removed).
        update_block(&path, "laptop", "2.2.2.2", 2222, true, None, &[]).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.contains("User bob"));
        assert!(!content.contains("IdentityFile"));
        // IdentitiesOnly stays even without credentials: with no IdentityFile
        // at all, ssh must go straight to the password prompt.
        assert!(content.contains("Host laptop\n    HostName 2.2.2.2\n    Port 2222\n    IdentitiesOnly yes\n"));

        // Port line omitted when not explicit.
        update_block(&path, "laptop", "2.2.2.2", 22, false, None, &[]).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.contains("Port"));
        assert!(content.contains("HostName 2.2.2.2"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_block_replaces_an_existing_block_with_credentials() {
        let (dir, path) = test_config("update-replace");
        fs::write(
            &path,
            "Host laptop\n    HostName 9.9.9.9\n    User old\n\nHost other\n    HostName 3.3.3.3\n",
        )
        .unwrap();
        let keys = vec!["/home/alice/.ssh/id_regroup_alice@laptop".to_string()];
        update_block(&path, "laptop", "2.2.2.2", 22, false, Some("bob"), &keys).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.contains("9.9.9.9"), "old block replaced");
        assert!(!content.contains("User old"), "old user replaced");
        assert!(content.contains("Host other\n    HostName 3.3.3.3\n"), "other block kept");
        assert!(content.contains("Host laptop\n    HostName 2.2.2.2\n    User bob\n    IdentityFile /home/alice/.ssh/id_regroup_alice@laptop\n    IdentitiesOnly yes\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_block_removes_only_the_named_block() {
        let dir = std::env::temp_dir().join(format!("regroup-ssh-cfg-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config");
        fs::write(
            &path,
            "Host keep\n    HostName 1.1.1.1\n\nHost gone\n    HostName 2.2.2.2\n    User bob\n\nHost multi other\n    HostName 3.3.3.3\n",
        )
        .unwrap();

        assert!(remove_block(&path, "gone").unwrap());
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("Host keep"), "unrelated block kept");
        assert!(!content.contains("2.2.2.2"), "named block removed");

        // Idempotent: a second call finds nothing.
        assert!(!remove_block(&path, "gone").unwrap());

        // A multi-pattern Host line matches any of its names, and the
        // whole block is removed.
        assert!(remove_block(&path, "other").unwrap());
        assert!(!fs::read_to_string(&path).unwrap().contains("3.3.3.3"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_block_rewrites_only_the_named_pattern() {
        let (dir, path) = test_config("rename");
        fs::write(
            &path,
            "Host keep\n    HostName 1.1.1.1\n\nHost laptop\n    HostName 2.2.2.2\n    Port 8022\n    User bob\n\nHost multi laptop2 other\n    HostName 3.3.3.3\n",
        )
        .unwrap();

        assert!(rename_block(&path, "laptop", "thinkpad").unwrap());
        let content = fs::read_to_string(&path).unwrap();
        // The renamed block keeps its body.
        assert!(content.contains("Host thinkpad\n    HostName 2.2.2.2\n    Port 8022\n    User bob\n"));
        assert!(!content.contains("Host laptop\n"), "old alias gone");
        // Unrelated blocks are untouched.
        assert!(content.contains("Host keep\n    HostName 1.1.1.1\n"));
        // A multi-pattern line keeps its other patterns.
        assert!(content.contains("Host multi laptop2 other\n    HostName 3.3.3.3\n"));

        // Renaming a pattern on a multi-pattern line replaces just that token.
        assert!(rename_block(&path, "laptop2", "x1").unwrap());
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("Host multi x1 other\n"));

        // Idempotent: a second call finds nothing.
        assert!(!rename_block(&path, "laptop", "thinkpad").unwrap());

        // A name that is no Host pattern: nothing found, file unchanged.
        let before = fs::read_to_string(&path).unwrap();
        assert!(!rename_block(&path, "ghost", "new").unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn has_foreign_host_detects_a_clashing_block_only() {
        let content = "Host keep\n    HostName 1.1.1.1\n\nHost laptop\n    HostName 2.2.2.2\n\nHost multi laptop2 other\n    HostName 3.3.3.3\n";
        // "thinkpad" is used by no other block.
        assert!(!has_foreign_host(content, "thinkpad", "laptop"));
        // "laptop2" is a pattern on a line that does not carry "laptop".
        assert!(has_foreign_host(content, "laptop2", "laptop"));
        // "laptop" itself is on the line carrying "laptop" — not foreign.
        assert!(!has_foreign_host(content, "laptop", "laptop"));
        // A multi-pattern line carrying BOTH names is not foreign either.
        assert!(!has_foreign_host(
            "Host old new\n    HostName 4.4.4.4\n",
            "new",
            "old"
        ));
        // "keep" belongs to another block.
        assert!(has_foreign_host(content, "keep", "laptop"));
    }

    #[test]
    fn missing_config_file_reads_as_empty() {
        // No config file written: update_block creates it from scratch.
        let (dir, path) = test_config("missing");
        assert!(!path.exists());
        update_block(&path, "laptop", "2.2.2.2", 22, false, None, &[]).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("Host laptop\n    HostName 2.2.2.2\n"));

        // remove_block / rename_block on a missing file find nothing and
        // do not create the file.
        let (dir2, path2) = test_config("missing2");
        assert!(!remove_block(&path2, "laptop").unwrap());
        assert!(!path2.exists());
        assert!(!rename_block(&path2, "laptop", "thinkpad").unwrap());
        assert!(!path2.exists());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
    }

    #[test]
    fn config_read_errors_are_propagated_without_overwriting() {
        let (dir, path) = test_config("read-error");
        // Invalid UTF-8 makes read_to_string fail even though the path
        // exists. Treating this as an empty config would overwrite data.
        fs::write(&path, [0xff, 0xfe]).unwrap();

        let err = update_block(&path, "laptop", "2.2.2.2", 22, false, None, &[])
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("cannot read"));
        assert!(err.to_string().contains(&path.display().to_string()));
        assert!(remove_block(&path, "laptop").is_err());
        assert!(rename_block(&path, "laptop", "thinkpad").is_err());
        assert_eq!(fs::read(&path).unwrap(), vec![0xff, 0xfe]);

        let _ = fs::remove_dir_all(&dir);
    }
}
