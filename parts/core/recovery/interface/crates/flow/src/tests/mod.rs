//! The flow driven through whole recoveries.

use std::path::PathBuf;

use services::disk::{
    DevicePartition, FirmwareReadiness, FirmwareState, RepairFailure,
};
use services::network::{Security, WirelessNetwork};
use services::recovery_service::{
    KeyProgress, KeyStatus, QueuePlace, RecoveryCode, RecoveryFailure,
};

use super::*;

mod firmware;
mod key_request;
mod log_export;
mod network;
mod partitions;
mod repair;

fn network(name: &str, security: Security) -> WirelessNetwork {
    WirelessNetwork {
        name: name.to_string(),
        access_point_address: format!("{name} address"),
        signal: 80,
        security,
    }
}

fn networks_scanned(networks: Vec<WirelessNetwork>) -> TaskResult {
    TaskResult::NetworksScanned { network_task_number: 1, result: Ok(networks) }
}

/// The scan of the network phase takes the first network number and the
/// connection after it the second.
const CONNECTION_NUMBER: u32 = 2;

const INTERVAL: Duration = Duration::from_secs(5);
const SERIAL_NUMBER: &str = "PF123456";
const ADDRESS: &str = "https://example.org";
const PLAIN_ADDRESS: &str = "http://example.org";

fn assert_phase(flow: &Flow, problem: Problem, phase: usize) {
    assert_eq!(flow.view(), &View::Phases);
    assert_eq!(flow.progress(), Some((problem, phase)));
}

fn partition(name: &str, serial_number: &str) -> DevicePartition {
    DevicePartition {
        device: PathBuf::from(format!("/dev/{name}")),
        serial_number: serial_number.to_string(),
        disk: name.to_string(),
    }
}

/// A flow at the start view, with the EFI partition of the device found.
fn started_flow() -> Flow {
    let mut flow = Flow::new();
    flow.start();
    flow.receive_task_result(TaskResult::DevicePartitionsFound {
        partitions: vec![partition("vda1", SERIAL_NUMBER)],
    });
    flow.receive_task_result(TaskResult::DevicePartitionRead {
        problem: None,
        locale: None,
        address: None,
    });
    flow
}

fn at_network_phase() -> Flow {
    let mut flow = started_flow();
    flow.choose_problem(Problem::ForgottenPin);
    flow.proceed_from_view();
    flow.receive_task_result(TaskResult::NetworkConnectionChecked {
        connected: false,
    });
    flow
}

fn at_code_phase() -> Flow {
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
    flow
}

fn key_status(progress: KeyProgress) -> KeyStatus {
    KeyStatus { progress, check_interval: INTERVAL }
}

fn key_request_status_result(
    request_number: u32,
    result: Result<KeyProgress, RecoveryFailure>,
) -> TaskResult {
    TaskResult::KeyRequestChecked {
        request_number,
        result: result.map(key_status),
    }
}

fn saved_request_resumed(status: Option<KeyStatus>) -> TaskResult {
    TaskResult::SavedRequestResumed { request_number: 1, result: Ok(status) }
}

fn key_request_cancelled(
    request_number: u32,
    result: Result<(), RecoveryFailure>,
) -> TaskResult {
    TaskResult::KeyRequestCancelled { request_number, result }
}

fn code_entry_view(refusal: Option<CodeRefusal>) -> View {
    View::EnterCode { serial_number: SERIAL_NUMBER.to_string(), refusal }
}

/// Goes from the code phase to the resume, which takes the first request
/// number.
fn use_recovery_service(flow: &mut Flow) -> Option<FlowTask> {
    flow.proceed_from_view();
    flow.submit_address(ADDRESS)
}

fn at_code_view() -> Flow {
    let mut flow = at_code_phase();
    use_recovery_service(&mut flow);
    flow.receive_task_result(saved_request_resumed(None));
    flow
}

fn queue_joined(result: Result<KeyProgress, RecoveryFailure>) -> TaskResult {
    TaskResult::QueueJoined {
        request_number: 2,
        result: result.map(key_status),
    }
}

/// The first request number resumes, the join after it takes the second.
fn flow_waiting_for_key() -> Flow {
    let mut flow = at_code_view();
    flow.submit_code("abcd 2345");
    flow.receive_task_result(queue_joined(Ok(KeyProgress::WaitingForKey(
        None,
    ))));
    flow
}

fn at_repair() -> Flow {
    let mut flow = flow_waiting_for_key();
    flow.receive_task_result(key_request_status_result(
        2,
        Ok(KeyProgress::KeyReceived),
    ));
    flow
}

fn firmware_checked(
    readiness: FirmwareReadiness,
    requestable: bool,
) -> TaskResult {
    TaskResult::FirmwareChecked {
        result: Ok(FirmwareState {
            readiness,
            tpm_clear_requestable: requestable,
        }),
    }
}
