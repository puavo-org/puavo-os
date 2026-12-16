//! The network phase: the connection check, scans and joining a network.

use super::*;

#[test]
fn a_connected_device_skips_the_network_phase() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::ForgottenPin);
    let task = flow.proceed_from_view();
    assert_eq!(task, Some(FlowTask::CheckNetworkConnection));
    flow.receive_task_result(TaskResult::NetworkConnectionChecked {
        connected: true,
    });
    assert_phase(&flow, Problem::ForgottenPin, 1);
}

#[test]
fn a_personal_network_asks_for_a_passphrase_and_connects_with_it() {
    let mut flow = at_network_phase();
    flow.receive_task_result(networks_scanned(vec![network(
        "School",
        Security::Personal,
    )]));
    flow.select_network(0);
    assert!(matches!(flow.view(), View::Passphrase { .. }));
    let passphrase = Passphrase::new("secret".into());
    let task = flow.submit_passphrase(passphrase.clone());
    assert_eq!(
        task,
        Some(FlowTask::ConnectNetwork {
            network_task_number: CONNECTION_NUMBER,
            access_point_address: "School address".to_string(),
            passphrase: Some(passphrase),
        })
    );
}

#[test]
fn an_open_network_connects_without_a_passphrase() {
    let mut flow = at_network_phase();
    flow.receive_task_result(networks_scanned(vec![network(
        "Guest",
        Security::Open,
    )]));
    let task = flow.select_network(0);
    assert!(matches!(
        task,
        Some(FlowTask::ConnectNetwork { passphrase: None, .. })
    ));
}

#[test]
fn an_enterprise_network_is_not_supported_yet() {
    let mut flow = at_network_phase();
    flow.receive_task_result(networks_scanned(vec![network(
        "Staff",
        Security::Enterprise,
    )]));
    assert_eq!(flow.select_network(0), None);
    assert_eq!(flow.view(), &View::Notice(Notice::EnterpriseNotSupported));
}

#[test]
fn empty_scans_repeat_only_a_few_times_on_their_own() {
    let mut flow = at_network_phase();
    for network_task_number in 1..=AUTOMATIC_RESCANS {
        let result = Ok(Vec::new());
        let task_result =
            TaskResult::NetworksScanned { network_task_number, result };
        assert_eq!(
            flow.receive_task_result(task_result),
            Some(FlowTask::ScanNetworksLater)
        );
        assert_eq!(
            flow.receive_task_result(TaskResult::NetworkRescanDue),
            Some(FlowTask::ScanNetworks {
                network_task_number: network_task_number + 1
            })
        );
    }
    let last = TaskResult::NetworksScanned {
        network_task_number: AUTOMATIC_RESCANS + 1,
        result: Ok(Vec::new()),
    };
    assert_eq!(flow.receive_task_result(last), None);
    assert!(matches!(
        flow.rescan_networks(),
        Some(FlowTask::ScanNetworks { .. })
    ));
}

#[test]
fn a_scan_superseded_by_a_newer_one_is_dropped() {
    let mut flow = at_network_phase();
    flow.go_back_from_view();
    flow.proceed_from_view();
    flow.receive_task_result(TaskResult::NetworkConnectionChecked {
        connected: false,
    });
    flow.receive_task_result(networks_scanned(vec![network(
        "Open",
        Security::Open,
    )]));
    assert!(matches!(flow.view(), View::Networks { scanning: true, .. }));
}

#[test]
fn a_shown_list_is_not_replaced_by_a_scan_result() {
    let mut flow = at_network_phase();
    flow.receive_task_result(networks_scanned(vec![network(
        "School",
        Security::Personal,
    )]));
    flow.receive_task_result(networks_scanned(vec![network(
        "Open",
        Security::Open,
    )]));
    let View::Networks { networks, .. } = flow.view() else {
        panic!("the network list is not shown");
    };
    assert_eq!(networks[0].name, "School");
}

#[test]
fn back_while_connecting_drops_the_late_result() {
    let mut flow = at_network_phase();
    flow.receive_task_result(networks_scanned(vec![network(
        "Guest",
        Security::Open,
    )]));
    flow.select_network(0);
    flow.go_back_from_view();
    flow.receive_task_result(TaskResult::NetworkConnected {
        network_task_number: CONNECTION_NUMBER,
        result: Ok(()),
    });
    assert!(matches!(flow.view(), View::Networks { .. }));
}

#[test]
fn a_connection_finishes_the_network_phase() {
    let mut flow = at_network_phase();
    flow.receive_task_result(networks_scanned(vec![network(
        "Guest",
        Security::Open,
    )]));
    flow.select_network(0);
    flow.receive_task_result(TaskResult::NetworkConnected {
        network_task_number: CONNECTION_NUMBER,
        result: Ok(()),
    });
    assert_phase(&flow, Problem::ForgottenPin, 1);
}

#[test]
fn another_network_is_chosen_from_the_phases_after_the_network_phase() {
    let mut flow = at_code_phase();
    assert_eq!(
        flow.change_network(),
        Some(FlowTask::ScanNetworks { network_task_number: 3 })
    );
    flow.receive_task_result(TaskResult::NetworksScanned {
        network_task_number: 3,
        result: Ok(vec![network("Other", Security::Open)]),
    });
    flow.select_network(0);
    flow.receive_task_result(TaskResult::NetworkConnected {
        network_task_number: 4,
        result: Ok(()),
    });
    assert_phase(&flow, Problem::ForgottenPin, 1);
}

#[test]
fn no_network_is_changed_before_the_network_phase() {
    let mut flow = started_flow();
    flow.choose_problem(Problem::ForgottenPin);
    let task = flow.change_network();
    assert_eq!(task, None);
    assert_phase(&flow, Problem::ForgottenPin, 0);
}
