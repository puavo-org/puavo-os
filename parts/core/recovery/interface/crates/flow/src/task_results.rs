//! How the results of the service tasks move the flow on. Each result has
//! a method of its own, which checks that the result still fits the view.

use services::disk::{
    DevicePartition, FirmwareReadiness, FirmwareState, LogExportFailure,
    RepairFailure,
};
use services::network::{NetworkFailure, WirelessNetwork};
use services::recovery_service::{KeyProgress, KeyStatus, RecoveryFailure};

use crate::{
    AUTOMATIC_RESCANS, CodeRefusal, Flow, FlowTask, Notice, Problem,
    TaskResult, UNREACHABLE_CHECKS, View,
};

impl Flow {
    /// Moves the flow on after a service task ended. A result that no longer
    /// fits the view, such as a scan result after the person went back, is
    /// dropped.
    pub fn receive_task_result(
        &mut self,
        task_result: TaskResult,
    ) -> Option<FlowTask> {
        match task_result {
            TaskResult::DevicePartitionsFound { partitions } => {
                self.receive_device_partitions(partitions)
            }
            TaskResult::DevicePartitionRead { problem, address, .. } => {
                self.receive_saved_request(problem, address);
                None
            }
            TaskResult::FirmwareChecked { result } => {
                self.receive_firmware_state(result);
                None
            }
            TaskResult::TpmClearRequested { result } => {
                self.receive_tpm_clear_request(result)
            }
            TaskResult::NetworkConnectionChecked { connected } => {
                self.receive_network_connection_check(connected)
            }
            TaskResult::NetworksScanned { network_task_number, result } => {
                self.receive_scanned_networks(network_task_number, result)
            }
            TaskResult::NetworkRescanDue => self.receive_network_rescan_due(),
            TaskResult::NetworkConnected { network_task_number, result } => {
                self.receive_network_connection(network_task_number, result);
                None
            }
            TaskResult::SavedRequestResumed { request_number, result } => {
                self.receive_resumed_request(request_number, result)
            }
            TaskResult::QueueJoined { request_number, result } => {
                self.receive_queue_join(request_number, result)
            }
            TaskResult::KeyRequestChecked { request_number, result } => {
                self.receive_key_request_check(request_number, result)
            }
            TaskResult::KeyRequestCancelled { request_number, result } => {
                self.receive_key_request_cancel(request_number, result);
                None
            }
            TaskResult::VaultRepaired { result } => {
                self.receive_vault_repair(result)
            }
            TaskResult::LogSaved { result } => {
                self.receive_log_export(result);
                None
            }
        }
    }

    /// Takes the one EFI partition of a device, or lets the person choose.
    fn receive_device_partitions(
        &mut self,
        mut partitions: Vec<DevicePartition>,
    ) -> Option<FlowTask> {
        if self.view != View::FindingDevice {
            return None;
        }
        if partitions.len() == 1 {
            return partitions.pop().map(|one| self.use_device_partition(one));
        }
        self.view = if partitions.is_empty() {
            View::Notice(Notice::NoDevicePartition)
        } else {
            View::ChoosePartition { partitions }
        };
        None
    }

    /// Offers the start, or continues the problem a saved request was made
    /// for.
    fn receive_saved_request(
        &mut self,
        problem: Option<Problem>,
        address: Option<String>,
    ) {
        if self.view != View::FindingSavedRequest {
            return;
        }
        self.service_address = address.unwrap_or_default();
        self.view = View::Start;
        if let Some(problem) = problem {
            self.show_phases_of(problem);
        }
    }

    /// Finishes the firmware phase on a ready firmware, or shows what the
    /// firmware setup must clear.
    fn receive_firmware_state(
        &mut self,
        result: Result<FirmwareState, RepairFailure>,
    ) {
        if self.view != View::CheckingFirmware {
            return;
        }
        match result {
            Ok(state) if state.readiness == FirmwareReadiness::Ready => {
                self.finish_phase()
            }
            Ok(state) => self.show_firmware_setup(state),
            Err(failure) => {
                self.view = View::Notice(Notice::RepairFailed(failure))
            }
        }
    }

    fn receive_tpm_clear_request(
        &mut self,
        result: Result<(), RepairFailure>,
    ) -> Option<FlowTask> {
        if !matches!(self.view, View::FirmwareSetup { .. }) {
            return None;
        }
        match result {
            // The firmware clears the TPM only at the next start.
            Ok(()) => Some(FlowTask::Restart),
            Err(failure) => {
                self.view = View::Notice(Notice::RepairFailed(failure));
                None
            }
        }
    }

    /// Finishes the network phase on a connected device, or lists the
    /// networks.
    fn receive_network_connection_check(
        &mut self,
        connected: bool,
    ) -> Option<FlowTask> {
        if self.view != View::CheckingConnection {
            return None;
        }
        if connected {
            self.finish_phase();
            return None;
        }
        self.scan_networks()
    }

    fn receive_scanned_networks(
        &mut self,
        network_task_number: u32,
        result: Result<Vec<WirelessNetwork>, NetworkFailure>,
    ) -> Option<FlowTask> {
        let scanning =
            matches!(self.view, View::Networks { scanning: true, .. });
        if !scanning || network_task_number != self.network_task_number {
            return None;
        }
        let Ok(networks) = result else {
            self.view = View::Notice(Notice::ScanFailed);
            return None;
        };
        let empty = networks.is_empty();
        self.view = View::Networks { networks, scanning: false };
        // A radio may find networks only some time after it starts.
        if !empty || self.automatic_rescans >= AUTOMATIC_RESCANS {
            return None;
        }
        self.automatic_rescans += 1;
        Some(FlowTask::ScanNetworksLater)
    }

    /// Scans again while the shown list is empty.
    fn receive_network_rescan_due(&mut self) -> Option<FlowTask> {
        match &self.view {
            View::Networks { networks, scanning: false }
                if networks.is_empty() =>
            {
                self.scan_networks()
            }
            _ => None,
        }
    }

    fn receive_network_connection(
        &mut self,
        network_task_number: u32,
        result: Result<(), NetworkFailure>,
    ) {
        let connecting = matches!(self.view, View::Connecting { .. });
        if !connecting || network_task_number != self.network_task_number {
            return;
        }
        match result {
            Ok(()) => self.finish_phase(),
            Err(failure) => {
                self.view = View::Notice(Notice::ConnectFailed(failure))
            }
        }
    }

    /// Continues a saved request, or asks for the code.
    fn receive_resumed_request(
        &mut self,
        request_number: u32,
        result: Result<Option<KeyStatus>, RecoveryFailure>,
    ) -> Option<FlowTask> {
        if self.view != View::Requesting
            || request_number != self.request_number
        {
            return None;
        }
        match result {
            Ok(Some(status)) => self.receive_key_request_status(Ok(status)),
            Ok(None) => {
                self.show_code_view(None);
                None
            }
            Err(failure) => self.refuse_code(failure),
        }
    }

    fn receive_queue_join(
        &mut self,
        request_number: u32,
        result: Result<KeyStatus, RecoveryFailure>,
    ) -> Option<FlowTask> {
        if self.view != View::Requesting
            || request_number != self.request_number
        {
            return None;
        }
        match result {
            Ok(status) => self.receive_key_request_status(Ok(status)),
            Err(failure) => self.refuse_code(failure),
        }
    }

    fn receive_key_request_check(
        &mut self,
        request_number: u32,
        result: Result<KeyStatus, RecoveryFailure>,
    ) -> Option<FlowTask> {
        let waiting = matches!(
            self.view,
            View::WaitingForKey { .. } | View::WaitingForCode
        );
        if !waiting || request_number != self.request_number {
            return None;
        }
        self.receive_key_request_status(result)
    }

    /// Tells where the log went, or why it did not.
    fn receive_log_export(&mut self, result: Result<String, LogExportFailure>) {
        if self.view != View::SavingLog {
            return;
        }
        self.view = View::Notice(match result {
            Ok(disk) => Notice::LogSaved { disk },
            Err(failure) => Notice::LogNotSaved(failure),
        });
    }

    /// Asks for the code again after a cancel, or tells that the cancel
    /// failed.
    fn receive_key_request_cancel(
        &mut self,
        request_number: u32,
        result: Result<(), RecoveryFailure>,
    ) {
        if self.view != View::Requesting
            || request_number != self.request_number
        {
            return;
        }
        match result {
            Ok(()) => self.show_code_view(None),
            Err(failure) => {
                self.view = View::Notice(Notice::RecoveryFailed(failure));
            }
        }
    }

    /// Shows why a join or a saved request failed in the code view, so the
    /// person may type the code again or another one. A failure of the
    /// address shows in the service view, and only a device without its
    /// files ends there.
    fn refuse_code(&mut self, failure: RecoveryFailure) -> Option<FlowTask> {
        let refusal = match failure {
            RecoveryFailure::NoBundle => {
                return self.fail_request(failure);
            }
            RecoveryFailure::MalformedAddress | RecoveryFailure::Untrusted => {
                self.show_service_view(Some(failure));
                return None;
            }
            RecoveryFailure::CodeNotAccepted => CodeRefusal::NotAccepted,
            RecoveryFailure::CodeInUse => CodeRefusal::InUse,
            RecoveryFailure::CodeEnded => CodeRefusal::Ended,
            other => CodeRefusal::Failed(other),
        };
        self.show_code_view(Some(refusal));
        None
    }

    fn receive_key_request_status(
        &mut self,
        result: Result<KeyStatus, RecoveryFailure>,
    ) -> Option<FlowTask> {
        let status = match result {
            Ok(status) => status,
            Err(RecoveryFailure::Unreachable)
                if self.unreachable_checks < UNREACHABLE_CHECKS =>
            {
                self.unreachable_checks += 1;
                return Some(self.check_key_request_later());
            }
            Err(failure) => return self.fail_request(failure),
        };

        self.unreachable_checks = 0;
        // The device checks less often the longer the queue.
        self.check_interval = status.check_interval;
        match status.progress {
            KeyProgress::KeyReceived => {
                self.finish_phase();
                return None;
            }
            KeyProgress::WaitingForKey(queue) => {
                self.view = View::WaitingForKey { queue };
            }
            KeyProgress::WaitingForCode => self.view = View::WaitingForCode,
        }
        Some(self.check_key_request_later())
    }

    /// Ends the request after a repair.
    fn receive_vault_repair(
        &mut self,
        result: Result<(), RepairFailure>,
    ) -> Option<FlowTask> {
        if self.view != View::Repairing {
            return None;
        }
        match result {
            Ok(()) => {
                self.finish_phase();
                Some(FlowTask::EndKeyRequest {
                    request_number: self.request_number,
                })
            }
            // The request stays open, so the repair can be tried again with
            // the key already received.
            Err(failure) => {
                self.view = View::Notice(Notice::RepairFailed(failure));
                None
            }
        }
    }

    /// Shows why the request failed. The request stays as the key recovery
    /// left it, and continues at the next try.
    fn fail_request(&mut self, failure: RecoveryFailure) -> Option<FlowTask> {
        self.view = View::Notice(Notice::RecoveryFailed(failure));
        None
    }

    fn check_key_request_later(&self) -> FlowTask {
        FlowTask::CheckKeyRequestLater {
            request_number: self.request_number,
            delay: self.check_interval,
        }
    }
}
