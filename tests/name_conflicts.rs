mod common;

use std::fs;

use common::*;
use regroup::cli::{
    NameConflict, add_device_to_config, device_name_taken, find_name_conflicts, unique_device_name,
};
use regroup::config::device::load_device_file;
use regroup::config::proxy;

#[test]
fn two_device_identities_claiming_one_name_are_detected_and_separated() {
    run_isolated(
        "two_device_identities_claiming_one_name_are_detected_and_separated",
        name_conflict_scenario,
    );
}

fn name_conflict_scenario() {
    let home = process_home();
    let home_str = home.to_str().unwrap();
    let ssh_config = home.join(".ssh/config");
    let first = device("shared-name", 11);
    let second = device("shared-name", 12);
    assert_eq!(first.name, second.name);
    assert_ne!(first.ssh_public_key, second.ssh_public_key);

    let first_port = 2201;
    let first_beacon = receive_beacon(&beacon(&first, "127.0.0.1", first_port), 11);
    serve_host_key(&first, first_port);
    let mut new_count = 0;
    add_device_to_config(
        home_str,
        &ssh_config,
        &first_beacon,
        "shared-name",
        &mut new_count,
    )
    .expect("first device is added");

    let root = config_root(&home);
    let first_path = proxy::device_file(&root, "shared-name").unwrap();
    let first_before = fs::read_to_string(&first_path).unwrap();

    // A different SSH identity announces the same name. The detection and
    // suggestion helpers used by the acceptance flow must separate them.
    let second_port = 2202;
    let second_beacon = receive_beacon(&beacon(&second, "127.0.0.1", second_port), 12);
    serve_host_key(&second, second_port);
    assert!(device_name_taken("shared-name", home_str, &ssh_config));
    let conflicts = find_name_conflicts("shared-name", home_str, &ssh_config);
    assert!(conflicts.iter().any(|c| matches!(
        c,
        NameConflict::RegroupDevice { device_name } if device_name == "shared-name"
    )));
    assert!(
        conflicts
            .iter()
            .any(|c| matches!(c, NameConflict::DeviceFileOnDisk))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| matches!(c, NameConflict::SshConfigBlock))
    );

    let suggested = unique_device_name("shared-name", home_str, &ssh_config);
    assert_eq!(suggested, "shared-name-2");
    add_device_to_config(
        home_str,
        &ssh_config,
        &second_beacon,
        &suggested,
        &mut new_count,
    )
    .expect("second identity is added under the free name");

    // The original identity and its file are untouched; both keys now coexist.
    assert_eq!(fs::read_to_string(&first_path).unwrap(), first_before);
    assert_eq!(
        load_device_file(&first_path).unwrap().ssh_public_key,
        first.ssh_public_key
    );
    let second_path = proxy::device_file(&root, &suggested).unwrap();
    assert_eq!(
        load_device_file(&second_path).unwrap().ssh_public_key,
        second.ssh_public_key
    );
    let ssh_text = fs::read_to_string(&ssh_config).unwrap();
    assert!(ssh_text.contains("Host shared-name\n"));
    assert!(ssh_text.contains(&format!("    Port {first_port}\n")));
    assert!(ssh_text.contains("Host shared-name-2\n"));
    assert!(ssh_text.contains(&format!("    Port {second_port}\n")));
    let known_hosts = fs::read_to_string(home.join(".ssh/known_hosts")).unwrap();
    assert!(known_hosts.contains(first.ssh_public_key.as_str()));
    assert!(known_hosts.contains(second.ssh_public_key.as_str()));
    assert_eq!(new_count, 2);
}
