#![cfg(unix)]

mod common;

use std::fs;

use common::*;
use regroup::config::connection::{Connection, connection_file_path, save_connection};
use regroup::config::device::save_device_file;
use regroup::config::proxy::{ensure_tmp_dir, write_tmp_device_file, write_tmp_user_file};
use regroup::config::settings::save_global_settings;
use regroup::config::users::{ensure_local_user_file, user_file_path};
use regroup::config::{DEVICES_DIR, GIT_DIR, GlobalSettings, device_file_path};

#[test]
fn config_files_and_directories_are_owner_only_on_create_and_rewrite() {
    run_isolated(
        "config_files_and_directories_are_owner_only_on_create_and_rewrite",
        permissions_scenario,
    );
}

fn permissions_scenario() {
    let home = process_home();
    let root = config_root(&home);
    let repo = root.join(GIT_DIR);
    fs::create_dir_all(&repo).unwrap();

    // Local settings: new files and deliberately broadened rewrites are both
    // tightened to owner read/write.
    let settings = GlobalSettings {
        udp_port: 4242,
        wait_secs: 10,
    };
    save_global_settings(&root, &settings).unwrap();
    let settings_path = root.join("settings.json");
    assert_mode(&settings_path, 0o600);
    set_mode(&settings_path, 0o644);
    save_global_settings(&root, &settings).unwrap();
    assert_mode(&settings_path, 0o600);

    // The temporary overlay is private both when created and when an existing
    // directory with a broader mode is reused.
    let tmp = ensure_tmp_dir(&root).unwrap();
    assert_mode(&tmp, 0o700);
    set_mode(&tmp, 0o755);
    assert_eq!(ensure_tmp_dir(&root).unwrap(), tmp);
    assert_mode(&tmp, 0o700);

    // Creating a user also creates each missing per-device directory with
    // owner-only permissions. Reusing an existing users directory tightens it.
    assert!(ensure_local_user_file(&repo, "device-a", "alice").unwrap());
    let devices_dir = repo.join(DEVICES_DIR);
    let device_dir = devices_dir.join("device-a");
    let users_dir = device_dir.join("users");
    let user_path = user_file_path(&repo, "device-a", "alice");
    assert_mode(&devices_dir, 0o700);
    assert_mode(&device_dir, 0o700);
    assert_mode(&users_dir, 0o700);
    assert_mode(&user_path, 0o600);
    set_mode(&users_dir, 0o755);
    assert!(ensure_local_user_file(&repo, "device-a", "bob").unwrap());
    assert_mode(&users_dir, 0o700);
    assert_mode(&user_file_path(&repo, "device-a", "bob"), 0o600);

    // Authoritative device files are tightened on every save. Their parent
    // already exists here, as it does in the production creation flow.
    let own_device = device("device-a", 21);
    let device_path = device_file_path(&repo, &own_device.name);
    save_device_file(&device_path, &own_device).unwrap();
    assert_mode(&device_path, 0o600);
    set_mode(&device_path, 0o644);
    save_device_file(&device_path, &own_device).unwrap();
    assert_mode(&device_path, 0o600);

    // Connection records use the same file and directory modes on create and
    // rewrite.
    let connection = Connection::new(
        "alice",
        "device-a",
        "bob",
        "device-b",
        "ssh-ed25519 AAAA",
        "/home/alice/.ssh/id_regroup",
        "2026-01-01T00:00:00Z",
    );
    save_connection(&repo, "device-a", &connection, "alice").unwrap();
    let connection_path = connection_file_path(&repo, "device-a", &connection).unwrap();
    let connections_dir = connection_path.parent().unwrap();
    assert_mode(connections_dir, 0o700);
    assert_mode(&connection_path, 0o600);
    set_mode(connections_dir, 0o755);
    set_mode(&connection_path, 0o644);
    save_connection(&repo, "device-a", &connection, "alice").unwrap();
    assert_mode(connections_dir, 0o700);
    assert_mode(&connection_path, 0o600);

    // Beacon placeholders and temporary users never receive broader modes,
    // including when their existing files and directories are rewritten.
    let other_device = device("device-b", 22);
    let tmp_device = write_tmp_device_file(&root, "device-b", &other_device).unwrap();
    let tmp_device_dir = tmp_device.parent().unwrap();
    assert_mode(tmp_device_dir, 0o700);
    assert_mode(&tmp_device, 0o600);
    set_mode(tmp_device_dir, 0o755);
    set_mode(&tmp_device, 0o644);
    write_tmp_device_file(&root, "device-b", &other_device).unwrap();
    assert_mode(tmp_device_dir, 0o700);
    assert_mode(&tmp_device, 0o600);

    let tmp_user = write_tmp_user_file(&root, "device-b", "bob").unwrap();
    let tmp_user_dir = tmp_user.parent().unwrap();
    assert_mode(tmp_user_dir, 0o700);
    assert_mode(&tmp_user, 0o600);
    set_mode(tmp_user_dir, 0o755);
    set_mode(&tmp_user, 0o644);
    write_tmp_user_file(&root, "device-b", "bob").unwrap();
    assert_mode(tmp_user_dir, 0o700);
    assert_mode(&tmp_user, 0o600);
}
