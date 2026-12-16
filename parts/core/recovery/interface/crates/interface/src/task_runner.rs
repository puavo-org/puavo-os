//! Runs the tasks the flow asks for, each on its own thread, and hands
//! back their results.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use flow::{FlowTask, Problem, TaskResult};
use log::{debug, warn};
use services::disk::{self, EfiPartition, RepairFailure};
use services::network;
use services::network::Passphrase;
use services::recovery_service::{
    RecoveryCode, ServiceKeyRecovery, read_saved_purpose, read_service_address,
};

use crate::power;

/// How long an empty scan waits before the next one.
const RESCAN_DELAY: Duration = Duration::from_secs(3);

/// Runs tasks with the services of the device. The key recovery keeps
/// its request between calls, so the threads share it.
pub struct TaskRunner {
    key_recovery: Arc<ServiceKeyRecovery>,
    sender: Sender<TaskResult>,
    task_results: Receiver<TaskResult>,
}

impl Default for TaskRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskRunner {
    pub fn new() -> Self {
        let (sender, task_results) = channel();
        TaskRunner { key_recovery: Arc::default(), sender, task_results }
    }

    /// Starts a task without waiting for it. Restarts happen at once.
    pub fn run_task(&self, task: FlowTask) {
        debug!("running {task:?}");
        match task {
            FlowTask::Restart => return power::restart(),
            FlowTask::OpenFirmwareSetup => return power::open_firmware_setup(),
            _ => {}
        }
        let sender = self.sender.clone();
        let key_recovery = Arc::clone(&self.key_recovery);
        thread::spawn(move || {
            if let Some(task_result) = run_on_thread(task, &key_recovery) {
                debug!("the task ended with {task_result:?}");
                let _ = sender.send(task_result);
            }
        });
    }

    /// The result of the next task that ended, if one did.
    pub fn next_task_result(&self) -> Option<TaskResult> {
        self.task_results.try_recv().ok()
    }
}

/// Runs a task to its end. A task with no result for the flow gives none.
fn run_on_thread(
    task: FlowTask,
    key_recovery: &ServiceKeyRecovery,
) -> Option<TaskResult> {
    let task_result = match task {
        FlowTask::Restart | FlowTask::OpenFirmwareSetup => return None,
        FlowTask::FindDevicePartitions => find_device_partitions(),
        FlowTask::UseDevicePartition { device } => {
            use_device_partition(&device)
        }
        FlowTask::CheckFirmware => check_firmware(),
        FlowTask::RequestTpmClear => request_tpm_clear(),
        FlowTask::SaveLog { serial_number } => save_log(&serial_number),
        FlowTask::CheckNetworkConnection => check_network_connection(),
        FlowTask::ScanNetworks { network_task_number } => {
            scan_networks(network_task_number)
        }
        FlowTask::ScanNetworksLater => scan_networks_later(),
        FlowTask::ConnectNetwork {
            network_task_number,
            access_point_address,
            passphrase,
        } => connect_network(
            network_task_number,
            &access_point_address,
            passphrase.as_ref(),
        ),
        FlowTask::ResumeSavedRequest { request_number, problem, address } => {
            resume_saved_request(
                key_recovery,
                request_number,
                problem,
                &address,
            )
        }
        FlowTask::JoinQueue { request_number, problem, code, address } => {
            join_queue(key_recovery, request_number, problem, &code, &address)
        }
        FlowTask::CheckKeyRequestLater { request_number, delay } => {
            check_key_request_later(key_recovery, request_number, delay)
        }
        FlowTask::CancelKeyRequest { request_number } => {
            cancel_key_request(key_recovery, request_number)
        }
        FlowTask::EndKeyRequest { request_number } => {
            key_recovery.end_request(request_number);
            return None;
        }
        FlowTask::RepairVault { request_number, problem } => {
            repair_vault(key_recovery, request_number, problem)
        }
    };
    Some(task_result)
}

fn check_firmware() -> TaskResult {
    TaskResult::FirmwareChecked { result: disk::read_firmware_state() }
}

fn request_tpm_clear() -> TaskResult {
    TaskResult::TpmClearRequested { result: disk::request_tpm_clear() }
}

fn save_log(serial_number: &str) -> TaskResult {
    TaskResult::LogSaved { result: disk::save_log(serial_number) }
}

fn check_network_connection() -> TaskResult {
    TaskResult::NetworkConnectionChecked { connected: network::is_connected() }
}

fn scan_networks(network_task_number: u32) -> TaskResult {
    TaskResult::NetworksScanned { network_task_number, result: network::scan() }
}

fn scan_networks_later() -> TaskResult {
    thread::sleep(RESCAN_DELAY);
    TaskResult::NetworkRescanDue
}

fn connect_network(
    network_task_number: u32,
    access_point_address: &str,
    passphrase: Option<&Passphrase>,
) -> TaskResult {
    TaskResult::NetworkConnected {
        network_task_number,
        result: network::connect(access_point_address, passphrase),
    }
}

fn resume_saved_request(
    key_recovery: &ServiceKeyRecovery,
    request_number: u32,
    problem: Problem,
    address: &str,
) -> TaskResult {
    let result =
        key_recovery.resume_request(request_number, problem.name(), address);
    TaskResult::SavedRequestResumed { request_number, result }
}

fn join_queue(
    key_recovery: &ServiceKeyRecovery,
    request_number: u32,
    problem: Problem,
    code: &RecoveryCode,
    address: &str,
) -> TaskResult {
    let result =
        key_recovery.join_queue(request_number, problem.name(), code, address);
    TaskResult::QueueJoined { request_number, result }
}

fn check_key_request_later(
    key_recovery: &ServiceKeyRecovery,
    request_number: u32,
    delay: Duration,
) -> TaskResult {
    thread::sleep(delay);
    let result = key_recovery.check_request(request_number);
    TaskResult::KeyRequestChecked { request_number, result }
}

fn cancel_key_request(
    key_recovery: &ServiceKeyRecovery,
    request_number: u32,
) -> TaskResult {
    let result = key_recovery.cancel_request(request_number);
    TaskResult::KeyRequestCancelled { request_number, result }
}

fn find_device_partitions() -> TaskResult {
    let partitions = disk::find_device_partitions().unwrap_or_else(|error| {
        warn!("failed to look for the EFI partitions: {error}");
        Vec::new()
    });
    TaskResult::DevicePartitionsFound { partitions }
}

/// Reads what the installer and an earlier start left on the partition.
fn use_device_partition(device: &Path) -> TaskResult {
    let locale = match EfiPartition::mount_device(device)
        .and_then(|partition| partition.read_locale())
    {
        Ok(locale) => locale,
        Err(error) => {
            warn!("failed to use {}: {error}", device.display());
            None
        }
    };
    // A request saved for an unknown purpose leaves the choice to the
    // person, and continues when they choose.
    let problem =
        read_saved_purpose().and_then(|purpose| Problem::from_name(&purpose));
    let address = read_service_address();
    TaskResult::DevicePartitionRead { problem, locale, address }
}

fn repair_vault(
    key_recovery: &ServiceKeyRecovery,
    request_number: u32,
    problem: Problem,
) -> TaskResult {
    let recovery_key = key_recovery.received_key(request_number);
    let result = match (problem, recovery_key) {
        (_, None) => Err(RepairFailure::NoKey),
        (Problem::ForgottenPin, Some(recovery_key)) => {
            disk::repair_forgotten_pin(recovery_key.as_bytes())
        }
        (Problem::FullReset, Some(recovery_key)) => {
            disk::reset_disk_encryption(recovery_key.as_bytes())
        }
        // The flow asks no repair for it.
        (Problem::CommandLine, Some(_)) => Err(RepairFailure::Failed(
            "the kernel command line has no repair".into(),
        )),
    };
    TaskResult::VaultRepaired { result }
}
