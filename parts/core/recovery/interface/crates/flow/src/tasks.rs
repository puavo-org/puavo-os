//! The tasks the flow asks the services to do, and their results.

use std::path::PathBuf;
use std::time::Duration;

use services::disk::{
    DevicePartition, FirmwareState, LogExportFailure, RepairFailure,
};
use services::network::{NetworkFailure, Passphrase, WirelessNetwork};
use services::recovery_service::{KeyStatus, RecoveryCode, RecoveryFailure};

use crate::Problem;

/// The result of a service task. Scans, connection attempts and requests
/// carry the number the flow gave them, so a late result of an earlier one
/// is dropped when the person left the view and came back to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskResult {
    NetworksScanned {
        network_task_number: u32,
        result: Result<Vec<WirelessNetwork>, NetworkFailure>,
    },
    NetworkConnected {
        network_task_number: u32,
        result: Result<(), NetworkFailure>,
    },
    NetworkRescanDue,
    NetworkConnectionChecked {
        connected: bool,
    },
    SavedRequestResumed {
        request_number: u32,
        /// The status of a saved request when one continues.
        result: Result<Option<KeyStatus>, RecoveryFailure>,
    },
    QueueJoined {
        request_number: u32,
        result: Result<KeyStatus, RecoveryFailure>,
    },
    KeyRequestChecked {
        request_number: u32,
        result: Result<KeyStatus, RecoveryFailure>,
    },
    KeyRequestCancelled {
        request_number: u32,
        result: Result<(), RecoveryFailure>,
    },
    VaultRepaired {
        result: Result<(), RepairFailure>,
    },
    /// The EFI partitions that contain a recovery bundle.
    DevicePartitionsFound {
        partitions: Vec<DevicePartition>,
    },
    /// The problem a saved request was made for, if one was found, the
    /// locale the device was installed with, such as fi_FI.UTF-8, and the
    /// address of the recovery service the installer wrote.
    DevicePartitionRead {
        problem: Option<Problem>,
        locale: Option<String>,
        address: Option<String>,
    },
    FirmwareChecked {
        result: Result<FirmwareState, RepairFailure>,
    },
    TpmClearRequested {
        result: Result<(), RepairFailure>,
    },
    /// The disk the log was saved to.
    LogSaved {
        result: Result<String, LogExportFailure>,
    },
}

/// A task the flow asks the services to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowTask {
    FindDevicePartitions,
    /// Takes a partition as the EFI partition of the device, and looks for
    /// a saved request on it.
    UseDevicePartition {
        device: PathBuf,
    },
    CheckNetworkConnection,
    ScanNetworks {
        network_task_number: u32,
    },
    ScanNetworksLater,
    ConnectNetwork {
        network_task_number: u32,
        access_point_address: String,
        passphrase: Option<Passphrase>,
    },
    ResumeSavedRequest {
        request_number: u32,
        problem: Problem,
        address: String,
    },
    JoinQueue {
        request_number: u32,
        problem: Problem,
        code: RecoveryCode,
        address: String,
    },
    CheckKeyRequestLater {
        request_number: u32,
        delay: Duration,
    },
    CancelKeyRequest {
        request_number: u32,
    },
    EndKeyRequest {
        request_number: u32,
    },
    RepairVault {
        request_number: u32,
        problem: Problem,
    },
    CheckFirmware,
    OpenFirmwareSetup,
    RequestTpmClear,
    Restart,
    /// Saves the log to a USB stick, in a file with the serial number of
    /// the device when it is known.
    SaveLog {
        serial_number: String,
    },
}
