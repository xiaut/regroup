//! Git synchronization operations
//!
//! This module handles git pull, push, and sync operations.

use std::io;
use std::path::Path;

// Git commands run through crate::ui::run_logged, which puts their output
// into the one log stream: during a temporary CLI pass (direct output
// mode) the output is forwarded live to the CLI — interactive prompts
// work — and recorded for the TUI Logs pane; otherwise it is captured and
// logged line by line.

/// Pull from a specific remote. `remote_name` may also be a URL: git
/// accepts a URL wherever a remote name is expected, which is how
/// per-user sync targets (no named remote) are reached.
pub fn git_pull_remote(repo_path: &Path, remote_name: &str) -> io::Result<()> {
    if !super::repo::is_git_repo(repo_path) {
        return Ok(());
    }

    crate::ui::log(&format!(
        "Pulling from git remote '{}' (may prompt for password)...",
        remote_name
    ));
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(repo_path)
        .arg("pull")
        .arg(remote_name)
        .arg("main");
    let output = crate::ui::run_logged(cmd)?;

    if !output.status.success() {
        // A fresh remote repository (git init without any commit) has no
        // `main` ref yet, so the pull fails with "couldn't find remote ref
        // main". That is the normal first contact, not an error: there is
        // nothing to pull and the push will create the branch. Check
        // semantically with ls-remote — git's error text is localized, so
        // parsing it is not reliable.
        if let Ok(false) = remote_has_main(repo_path, remote_name) {
            crate::ui::log(&format!(
                "  - {remote_name}: no 'main' on the remote yet — nothing to pull (the push will create it)"
            ));
            return Ok(());
        }
        return Err(io::Error::other(format!(
            "failed to pull from {}",
            remote_name
        )));
    }

    Ok(())
}

/// Does the remote (name or URL) know a `main` branch? Returns `Ok(false)`
/// when the remote is reachable but has no `main` ref (a fresh,
/// commit-less repository); `Err` when the remote cannot be queried at all.
pub fn remote_has_main(repo_path: &Path, remote_name: &str) -> io::Result<bool> {
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(repo_path)
        .arg("ls-remote")
        .arg(remote_name)
        .arg("refs/heads/main");
    let output = crate::ui::run_logged(cmd)?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "failed to ls-remote {}",
            remote_name
        )));
    }
    Ok(!String::from_utf8_lossy(&output.stdout).trim().is_empty())
}

/// Push to a specific remote. `remote_name` may also be a URL (see
/// [`git_pull_remote`]).
pub fn git_push_remote(repo_path: &Path, remote_name: &str) -> io::Result<()> {
    if !super::repo::is_git_repo(repo_path) {
        return Ok(());
    }

    crate::ui::log(&format!(
        "Pushing to git remote '{}' (may prompt for password)...",
        remote_name
    ));
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(repo_path)
        .arg("push")
        .arg(remote_name)
        .arg("main");
    let output = crate::ui::run_logged(cmd)?;

    if !output.status.success() {
        return Err(io::Error::other(format!(
            "failed to push to {}",
            remote_name
        )));
    }

    Ok(())
}

/// One sync target: `target` is what git receives on the command line (a
/// remote name or a URL) and `label` is how it is shown in the logs, e.g.
/// `user@device` for a per-user sync target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncTarget {
    pub label: String,
    pub target: String,
}

/// The per-target result of a sync: the pull and push results, so the
/// caller can tell which user@device pairs synced successfully.
#[derive(Clone, Debug)]
pub struct SyncOutcome {
    pub target: SyncTarget,
    pub pull: Result<(), String>,
    pub push: Result<(), String>,
}

impl SyncOutcome {
    /// Both directions succeeded.
    pub fn is_ok(&self) -> bool {
        self.pull.is_ok() && self.push.is_ok()
    }
}

/// Sync with specific targets: pull from all of them first, then push to
/// all of them. Each successful pull/push is logged through the ui
/// (activity pane in interactive mode). Returns one outcome per target.
///
/// Scoped syncs reach each user@device through its own URL, which needs no
/// named remote: git accepts a URL wherever a remote name is expected, so
/// every user@device can be synced — and prompt for its own password —
/// independently.
pub fn sync_with_targets(repo_path: &Path, targets: &[SyncTarget]) -> Vec<SyncOutcome> {
    let mut outcomes = Vec::new();

    if !super::repo::is_git_repo(repo_path) {
        return outcomes;
    }

    for t in targets {
        let pull = match git_pull_remote(repo_path, &t.target) {
            Ok(()) => {
                crate::ui::log(&format!("  - pulled from {}", t.label));
                Ok(())
            }
            Err(e) => Err(format!("pull from {}: {}", t.label, e)),
        };
        outcomes.push(SyncOutcome {
            target: t.clone(),
            pull,
            push: Err("not attempted".to_string()),
        });
    }

    for outcome in &mut outcomes {
        outcome.push = match git_push_remote(repo_path, &outcome.target.target) {
            Ok(()) => {
                crate::ui::log(&format!("  - pushed to {}", outcome.target.label));
                Ok(())
            }
            Err(e) => Err(format!("push to {}: {}", outcome.target.label, e)),
        };
    }

    outcomes
}

/// Add and commit a file
pub fn git_add_and_commit_file(
    repo_path: &Path,
    file_path: &Path,
    commit_message: &str,
) -> io::Result<()> {
    if !super::repo::is_git_repo(repo_path) {
        return Ok(());
    }

    // Add the file
    let mut add_cmd = std::process::Command::new("git");
    add_cmd.current_dir(repo_path)
        .arg("add")
        .arg(file_path);
    let add_output = crate::ui::run_logged(add_cmd)?;

    if !add_output.status.success() {
        return Err(io::Error::other("failed to add file"));
    }

    // Commit
    let mut commit_cmd = std::process::Command::new("git");
    commit_cmd.current_dir(repo_path)
        .arg("commit")
        .arg("-m")
        .arg(commit_message);
    let commit_output = crate::ui::run_logged(commit_cmd)?;

    if !commit_output.status.success() {
        // If commit fails because there's nothing to commit, that's okay
        // (file might have already been committed)
        return Ok(());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("run git");
        assert!(status.success(), "git {:?} failed", args);
    }

    fn temp_repo(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("regroup-sync-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["config", "user.email", "t@t"]);
        git(&dir, &["config", "user.name", "t"]);
        git(&dir, &["config", "pull.rebase", "true"]);
        dir.canonicalize().unwrap()
    }

    fn commit_file(repo: &Path, name: &str) {
        fs::write(repo.join(name), name).unwrap();
        git(repo, &["add", name]);
        git(repo, &["commit", "-qm", name]);
    }

    #[test]
    fn remote_has_main_distinguishes_fresh_repo_from_committed_one() {
        let local = temp_repo("has-main-local");
        let remote = temp_repo("has-main-remote");
        // Fresh remote: initialized but no commit yet, so no refs/heads/main.
        assert!(!remote_has_main(&local, remote.to_str().unwrap()).unwrap());
        commit_file(&remote, "f");
        assert!(remote_has_main(&local, remote.to_str().unwrap()).unwrap());
        let _ = fs::remove_dir_all(&local);
        let _ = fs::remove_dir_all(&remote);
    }

    #[test]
    fn pull_from_a_remote_without_main_is_not_an_error() {
        let local = temp_repo("pull-local");
        let remote = temp_repo("pull-remote");
        commit_file(&local, "a");
        // The remote has no main yet: the pull fails, but git_pull_remote
        // must treat it as "nothing to pull yet" and return Ok.
        assert!(git_pull_remote(&local, remote.to_str().unwrap()).is_ok());
        // Once the remote has a main, the pull succeeds (rebase, unrelated
        // histories).
        commit_file(&remote, "b");
        assert!(git_pull_remote(&local, remote.to_str().unwrap()).is_ok());
        let _ = fs::remove_dir_all(&local);
        let _ = fs::remove_dir_all(&remote);
    }

    #[test]
    fn pull_from_an_unreachable_remote_is_still_an_error() {
        let local = temp_repo("pull-unreachable");
        let missing = local.join("no-such-remote");
        assert!(git_pull_remote(&local, missing.to_str().unwrap()).is_err());
        let _ = fs::remove_dir_all(&local);
    }

    #[test]
    fn sync_with_targets_reports_one_outcome_per_target() {
        let local = temp_repo("outcomes-local");
        commit_file(&local, "a");
        // Bare remote, no main yet: pull is Ok (first contact), push creates main.
        let remote = std::env::temp_dir()
            .join(format!("regroup-sync-test-outcomes-remote-{}", std::process::id()));
        let _ = fs::remove_dir_all(&remote);
        fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "-q", "--bare", "-b", "main"]);
        let remote = remote.canonicalize().unwrap();
        let missing = local.join("no-such-remote");
        let targets = vec![
            SyncTarget {
                label: "alice@laptop".to_string(),
                target: remote.to_str().unwrap().to_string(),
            },
            SyncTarget {
                label: "bob@gone".to_string(),
                target: missing.to_str().unwrap().to_string(),
            },
        ];
        let outcomes = sync_with_targets(&local, &targets);
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes[0].is_ok(), "pull(first contact)+push(create main) must both be Ok: {:?} / {:?}", outcomes[0].pull, outcomes[0].push);
        assert!(!outcomes[1].is_ok(), "unreachable remote must fail both ways");
        let _ = fs::remove_dir_all(&local);
        let _ = fs::remove_dir_all(&remote);
    }
}
