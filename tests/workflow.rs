mod common;

use std::fs;

use common::*;
use regroup::cli::add_device_to_config;
use regroup::config::device::load_device_file;
use regroup::config::proxy;
use regroup::config::users::ensure_local_user_file;
use regroup::config::{DEVICES_DIR, TMP_DIR};
use regroup::git::sync::{SyncTarget, sync_with_targets};

#[test]
fn beacon_add_then_git_sync_round_trip_between_two_local_devices() {
    run_isolated(
        "beacon_add_then_git_sync_round_trip_between_two_local_devices",
        workflow_scenario,
    );
}

fn workflow_scenario() {
    let home_a = process_home();
    let home_b = isolated_home("device-b-home");
    let device_a = device("device-a", 1);
    let device_b = device("device-b", 2);
    let repo_a = init_device_repo(&home_a, &device_a);
    let repo_b = init_device_repo(&home_b, &device_b);

    // Device B announces a signed beacon. Device A receives it through the
    // real UDP listener, then accepts it under its announced name.
    let announced = beacon(&device_b, "127.0.0.1", 2222);
    let received = receive_beacon(&announced, 2);
    assert_eq!(received.name, device_b.name.as_str());
    assert_eq!(received.ssh_public_key, device_b.ssh_public_key);
    assert_eq!(received.signing_public_key, device_b.signing_public_key);

    serve_host_key(&device_b, announced.port);
    let ssh_config = home_a.join(".ssh/config");
    let mut new_count = 0;
    let added = add_device_to_config(
        home_a.to_str().unwrap(),
        &ssh_config,
        &received,
        &received.name,
        &mut new_count,
    )
    .expect("accepted beacon is added");
    assert_eq!(new_count, 1);
    assert_eq!(added.ssh_public_key, device_b.ssh_public_key);

    let root_a = config_root(&home_a);
    let placeholder = proxy::device_file(&root_a, "device-b").expect("placeholder path");
    assert!(placeholder.starts_with(root_a.join(TMP_DIR)));
    assert_eq!(
        load_device_file(&placeholder).unwrap().ssh_public_key,
        device_b.ssh_public_key
    );
    let ssh_text = fs::read_to_string(&ssh_config).unwrap();
    assert!(ssh_text.contains("Host device-b\n"));
    assert!(ssh_text.contains("    HostName 127.0.0.1\n"));
    let known_hosts = home_a.join(".ssh/known_hosts");
    assert!(
        fs::read_to_string(&known_hosts)
            .unwrap()
            .contains(device_b.ssh_public_key.as_str()),
        "verified host key is pinned inside the isolated HOME"
    );

    // First contact pulls B's authoritative file into A and pushes A's own
    // file into B. Local path URLs keep the test off SSH while exercising the
    // same production pull/push implementation.
    let target_b = SyncTarget {
        label: "device-b".to_string(),
        target: repo_b.to_string_lossy().into_owned(),
    };
    let outcomes = sync_with_targets(&repo_a, &[target_b]);
    assert_eq!(outcomes.len(), 1);
    assert!(
        outcomes[0].is_ok(),
        "A -> B sync failed: pull={:?}, push={:?}",
        outcomes[0].pull,
        outcomes[0].push
    );
    assert_clean(&repo_a);
    assert_clean(&repo_b);

    proxy::purge_tmp_overlaps(&root_a);
    let authoritative = proxy::device_file(&root_a, "device-b").expect("synced device");
    assert!(authoritative.starts_with(&repo_a));
    assert!(!placeholder.exists(), "stale tmp placeholder is purged");
    assert_eq!(
        load_device_file(&authoritative).unwrap().ssh_public_key,
        device_b.ssh_public_key
    );
    assert!(
        repo_b
            .join(DEVICES_DIR)
            .join("device-a/device.json")
            .exists()
    );

    // B writes a new user and syncs back to A.
    assert!(ensure_local_user_file(&repo_b, "device-b", "alice").unwrap());
    let b_user = repo_b.join(DEVICES_DIR).join("device-b/users/alice.json");
    commit_file(&repo_b, &b_user, "Add alice on device-b");
    let target_a = SyncTarget {
        label: "device-a".to_string(),
        target: repo_a.to_string_lossy().into_owned(),
    };
    let outcomes = sync_with_targets(&repo_b, &[target_a]);
    assert!(outcomes[0].is_ok(), "B -> A sync failed: {:?}", outcomes[0]);
    assert!(
        repo_a
            .join(DEVICES_DIR)
            .join("device-b/users/alice.json")
            .exists()
    );

    // A writes its own user and the final A -> B leg completes the round-trip.
    assert!(ensure_local_user_file(&repo_a, "device-a", "bob").unwrap());
    let a_user = repo_a.join(DEVICES_DIR).join("device-a/users/bob.json");
    commit_file(&repo_a, &a_user, "Add bob on device-a");
    let target_b = SyncTarget {
        label: "device-b".to_string(),
        target: repo_b.to_string_lossy().into_owned(),
    };
    let outcomes = sync_with_targets(&repo_a, &[target_b]);
    assert!(
        outcomes[0].is_ok(),
        "final A -> B sync failed: {:?}",
        outcomes[0]
    );
    assert!(
        repo_b
            .join(DEVICES_DIR)
            .join("device-a/users/bob.json")
            .exists()
    );

    for repo in [&repo_a, &repo_b] {
        assert!(repo.join(DEVICES_DIR).join("device-a/device.json").exists());
        assert!(repo.join(DEVICES_DIR).join("device-b/device.json").exists());
        assert_clean(repo);
    }
}
