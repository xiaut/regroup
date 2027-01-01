#![allow(dead_code)]

use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use ed25519_dalek::SigningKey;
use regroup::config::device::save_device_file;
use regroup::config::{CONFIG_DIR, Device, DeviceName, GIT_DIR, device_file_path, root_config_dir};
use regroup::discovery::beacon::{BeaconDevice, listen_beacons_on_socket};
use regroup::git::repo::git_init;
use regroup::git::sync::git_add_and_commit_file;
use regroup::signing::sign_beacon;
use regroup::ssh::keys::{SigningPublicKeyB64, SshPublicKey};

fn nonce() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn reject_symlink_components(path: &Path) {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => assert!(
                !metadata.file_type().is_symlink(),
                "sandbox path {} contains symlink {}",
                path.display(),
                ancestor.display()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("cannot inspect sandbox path {}: {e}", ancestor.display()),
        }
    }
}

fn canonical_sandbox_path(path: &Path) -> PathBuf {
    reject_symlink_components(path);
    fs::canonicalize(path).expect("resolve sandbox path")
}

fn create_sandbox_dir(path: &Path) -> PathBuf {
    reject_symlink_components(path);
    fs::create_dir_all(path).expect("create sandbox directory");
    canonical_sandbox_path(path)
}

fn sandbox_base() -> PathBuf {
    create_sandbox_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/integration-tests"))
}

/// A unique direct child of this worktree's ignored `target/integration-tests`
/// directory. Every existing component is rejected if it is a symlink.
pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    pub fn new(label: &str) -> Self {
        let base = sandbox_base();
        let path =
            create_sandbox_dir(&base.join(format!("{label}-{}-{}", std::process::id(), nonce())));
        assert_eq!(path.parent(), Some(base.as_path()));
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn home(&self, name: &str) -> PathBuf {
        let home = create_sandbox_dir(&self.path.join(name));
        assert_eq!(home.parent(), Some(self.path()));
        home
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const CHILD_ROOT_ENV: &str = "REGROUP_INTEGRATION_ROOT";
const CHILD_TOKEN_ENV: &str = "REGROUP_INTEGRATION_TOKEN";

#[cfg(unix)]
fn write_executable(path: &Path, contents: &str) {
    use std::os::unix::fs::PermissionsExt;

    fs::write(path, contents).expect("write test executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod test executable");
}

#[cfg(not(unix))]
fn write_executable(_path: &Path, _contents: &str) {
    panic!("the integration-test sandbox requires Unix");
}

/// Run a scenario in a fresh test process with an allowlisted environment.
/// The child proves its token, HOME, Git configuration, TMPDIR and fake SSH
/// paths before running tools or the scenario.
pub fn run_isolated(test_name: &str, scenario: fn()) {
    if std::env::var_os(CHILD_ROOT_ENV).is_some() || std::env::var_os(CHILD_TOKEN_ENV).is_some() {
        validate_child_environment();
        require_tools();
        scenario();
        return;
    }

    let driver = TestDir::new("isolated-driver");
    let home = driver.home("process-home");
    let bin = create_sandbox_dir(&driver.path().join("bin"));
    let fake_ssh = bin.join("ssh");
    write_executable(
        &fake_ssh,
        "#!/bin/sh\n# Real SSH is forbidden in integration tests.\nexit 1\n",
    );
    write_executable(
        &bin.join("ssh-keyscan"),
        r#"#!/bin/sh
# Answer only explicit host verification scans, never local identity probes.
if [ "${1:-}" = "-T" ] && [ "${2:-}" = "3" ] && [ "${3:-}" = "-p" ] && [ -f "$HOME/fake-keyscan-output" ]; then
    cat "$HOME/fake-keyscan-output"
    exit 0
fi
exit 1
"#,
    );
    write_executable(&bin.join("whoami"), "#!/bin/sh\nprintf 'regroup-test\\n'\n");

    let token = format!("{}-{}", std::process::id(), nonce());
    fs::write(driver.path().join("child-token"), token.as_bytes())
        .expect("write child identity token");
    let empty_git_config = driver.path().join("empty-gitconfig");
    fs::write(&empty_git_config, "").expect("create empty Git config");
    #[cfg(unix)]
    {
        set_mode(&driver.path().join("child-token"), 0o600);
        set_mode(&empty_git_config, 0o600);
    }
    let tmp = create_sandbox_dir(&driver.path().join("tmp"));
    let templates = create_sandbox_dir(&driver.path().join("git-templates"));
    let xdg_config = create_sandbox_dir(&driver.path().join("xdg-config"));
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&old_path)))
            .expect("join isolated PATH");

    let status = Command::new(std::env::current_exe().expect("current test executable"))
        .arg(test_name)
        .arg("--exact")
        .arg("--nocapture")
        .arg("--test-threads=1")
        .env_clear()
        .env(CHILD_ROOT_ENV, driver.path())
        .env(CHILD_TOKEN_ENV, token)
        .env("HOME", &home)
        .env("PATH", path)
        .env("TMPDIR", tmp)
        .env("USER", "regroup-test")
        .env("LOGNAME", "regroup-test")
        .env("RUST_BACKTRACE", "1")
        .env("XDG_CONFIG_HOME", xdg_config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty_git_config)
        .env("GIT_CONFIG_SYSTEM", &empty_git_config)
        .env("GIT_SSH_COMMAND", fake_ssh)
        .env("GIT_TEMPLATE_DIR", templates)
        .status()
        .expect("start isolated integration-test process");
    assert!(
        status.success(),
        "isolated integration test {test_name} failed with {status}"
    );
}

pub fn require_tools() {
    for tool in ["git", "ssh-keygen"] {
        assert!(
            Command::new(tool).output().is_ok(),
            "required test tool {tool} is unavailable"
        );
    }
}

fn isolated_root() -> PathBuf {
    let root = canonical_sandbox_path(&PathBuf::from(
        std::env::var_os(CHILD_ROOT_ENV).expect("isolated test root"),
    ));
    let expected = sandbox_base();
    assert_eq!(root.parent(), Some(expected.as_path()));
    root
}

pub fn process_home() -> PathBuf {
    let root = isolated_root();
    let home = canonical_sandbox_path(&PathBuf::from(
        std::env::var_os("HOME").expect("isolated HOME"),
    ));
    assert_eq!(home.parent(), Some(root.as_path()));
    home
}

pub fn isolated_home(name: &str) -> PathBuf {
    let root = isolated_root();
    let home = create_sandbox_dir(&root.join(name));
    assert_eq!(home.parent(), Some(root.as_path()));
    home
}

fn validate_child_environment() {
    let root = isolated_root();
    let _ = process_home();
    let expected_token =
        fs::read_to_string(root.join("child-token")).expect("read child identity token");
    let actual_token = std::env::var(CHILD_TOKEN_ENV).expect("child identity token");
    assert_eq!(actual_token, expected_token);

    let expected_bin = root.join("bin");
    let first_path = std::env::split_paths(&std::env::var_os("PATH").expect("isolated PATH"))
        .next()
        .expect("fake binary directory on PATH");
    assert_eq!(first_path, expected_bin);
    assert!(expected_bin.join("ssh").is_file());
    assert!(expected_bin.join("ssh-keyscan").is_file());
    assert_eq!(
        std::env::var_os("GIT_SSH_COMMAND").as_deref(),
        Some(expected_bin.join("ssh").as_os_str())
    );

    for variable in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        let configured = canonical_sandbox_path(&PathBuf::from(
            std::env::var_os(variable).expect("isolated Git config"),
        ));
        assert_eq!(configured, root.join("empty-gitconfig"));
    }
    assert_eq!(
        std::env::var_os("GIT_CONFIG_NOSYSTEM").as_deref(),
        Some(std::ffi::OsStr::new("1"))
    );
    assert_eq!(
        canonical_sandbox_path(&PathBuf::from(
            std::env::var_os("TMPDIR").expect("isolated TMPDIR")
        )),
        root.join("tmp")
    );
    assert_eq!(
        canonical_sandbox_path(&PathBuf::from(
            std::env::var_os("GIT_TEMPLATE_DIR").expect("isolated Git templates"),
        )),
        root.join("git-templates")
    );
}

/// Make the fake ssh-keyscan serve this device's key for one advertised port.
/// The output file is inside the verified isolated HOME, never the real one.
pub fn serve_host_key(device: &Device, port: u16) {
    let host = if port == 22 {
        "127.0.0.1".to_string()
    } else {
        format!("[127.0.0.1]:{port}")
    };
    let output = process_home().join("fake-keyscan-output");
    reject_symlink_components(&output);
    fs::write(
        &output,
        format!("{host} {}\n", device.ssh_public_key.as_str()),
    )
    .expect("stage fake host key");
    #[cfg(unix)]
    set_mode(&output, 0o600);
}

pub fn signing_key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

pub fn signing_public_key(seed: u8) -> SigningPublicKeyB64 {
    SigningPublicKeyB64::from(
        base64::engine::general_purpose::STANDARD
            .encode(signing_key(seed).verifying_key().to_bytes()),
    )
}

/// Build a genuine OpenSSH Ed25519 wire-format key from a deterministic key.
pub fn ssh_key(seed: u8) -> SshPublicKey {
    let mut blob = Vec::new();
    blob.extend_from_slice(&11u32.to_be_bytes());
    blob.extend_from_slice(b"ssh-ed25519");
    blob.extend_from_slice(&32u32.to_be_bytes());
    blob.extend_from_slice(&signing_key(seed).verifying_key().to_bytes());
    SshPublicKey::from(format!(
        "ssh-ed25519 {}",
        base64::engine::general_purpose::STANDARD.encode(blob)
    ))
}

pub fn device(name: &str, seed: u8) -> Device {
    Device {
        name: DeviceName::new(name.to_string()).unwrap(),
        ssh_public_key: ssh_key(seed),
        signing_public_key: signing_public_key(seed),
        port: 22,
        port_explicit: false,
        default_user: None,
    }
}

pub fn beacon(device: &Device, ip: &str, port: u16) -> BeaconDevice {
    BeaconDevice {
        name: device.name.as_str().to_string(),
        signing_public_key: device.signing_public_key.clone(),
        ssh_public_key: device.ssh_public_key.clone(),
        ip: ip.to_string(),
        port,
    }
}

/// Send a real signed datagram through the production UDP listener and return
/// the verified beacon it forwards. Retries are bounded; the test never waits
/// indefinitely on a socket or channel.
pub fn receive_beacon(announced: &BeaconDevice, seed: u8) -> BeaconDevice {
    let timestamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .to_string();
    let datagram = sign_beacon(
        &announced.name,
        &announced.ssh_public_key,
        &announced.ip,
        announced.port,
        &timestamp,
        &signing_key(seed),
    )
    .expect("sign beacon");

    let listener_socket = UdpSocket::bind(("127.0.0.1", 0)).expect("bind listener");
    let udp_port = listener_socket.local_addr().unwrap().port();
    let running = Arc::new(AtomicBool::new(true));
    let (tx, rx) = mpsc::channel();
    let listener = {
        let running = Arc::clone(&running);
        thread::spawn(move || {
            listen_beacons_on_socket(listener_socket, tx, ssh_key(250), running);
        })
    };

    let socket = UdpSocket::bind(("127.0.0.1", 0)).expect("bind sender");
    let target = ("127.0.0.1", udp_port);
    let deadline = Instant::now() + Duration::from_secs(5);
    let received = loop {
        socket
            .send_to(datagram.as_bytes(), target)
            .expect("send beacon");
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(device) => break Some(device),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            Err(_) => break None,
        }
    };

    running.store(false, Ordering::Relaxed);
    listener.join().expect("join beacon listener");
    received.expect("verified beacon before timeout")
}

pub fn init_device_repo(home: &Path, own_device: &Device) -> PathBuf {
    let home = home.to_str().expect("UTF-8 test home");
    let repo = root_config_dir(home).join(GIT_DIR);
    git_init(&repo).expect("initialize device repository");
    save_authoritative_device(&repo, own_device);
    repo
}

pub fn save_authoritative_device(repo: &Path, device: &Device) -> PathBuf {
    let path = device_file_path(repo, &device.name);
    fs::create_dir_all(path.parent().expect("device parent")).expect("create device directory");
    save_device_file(&path, device).expect("save authoritative device");
    git_add_and_commit_file(repo, &path, &format!("Add device {}", device.name))
        .expect("commit authoritative device");
    assert_clean(repo);
    path
}

pub fn commit_file(repo: &Path, path: &Path, message: &str) {
    git_add_and_commit_file(repo, path, message).expect("commit test file");
    assert_clean(repo);
}

pub fn assert_clean(repo: &Path) {
    let output = Command::new("git")
        .current_dir(repo)
        .args(["status", "--porcelain"])
        .output()
        .expect("run git status");
    assert!(
        output.status.success() && output.stdout.is_empty(),
        "repository {} is not clean: {}",
        repo.display(),
        String::from_utf8_lossy(&output.stdout)
    );
}

#[cfg(unix)]
pub fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .unwrap_or_else(|e| panic!("stat {}: {e}", path.display()))
        .permissions()
        .mode()
        & 0o777
}

#[cfg(unix)]
pub fn assert_mode(path: &Path, expected: u32) {
    assert_eq!(
        mode(path),
        expected,
        "unexpected mode on {}",
        path.display()
    );
}

#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod test file");
}

pub fn config_root(home: &Path) -> PathBuf {
    home.join(CONFIG_DIR)
}
