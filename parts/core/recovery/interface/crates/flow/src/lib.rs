//! The recovery flow: which view the person sees, how what the person does
//! and the results of the service tasks move it on, and which tasks it asks the
//! services to do. Each problem is a fixed list of phases.
//!
//! ```text
//!   Start ──choose──> Phases ──continue──> the current phase
//!     ^                 ^                        │
//!     └──────back───────┴──done, failed, back────┘
//! ```

mod person_input;
mod task_results;
mod tasks;
#[cfg(test)]
mod tests;
mod view;

use std::time::Duration;

use services::disk::{DevicePartition, FirmwareReadiness, FirmwareState};
use services::network::{Passphrase, WirelessNetwork};
use services::recovery_service::RecoveryFailure;

pub use tasks::{FlowTask, TaskResult};
pub use view::{
    CodeRefusal, FirmwareSetupAction, Notice, Phase, Problem, View,
};

/// Empty scans after which the flow stops scanning on its own, so a device
/// without a radio does not scan forever. The person can still scan again.
const AUTOMATIC_RESCANS: u32 = 5;

/// Checks in a row that may find the recovery service unreachable before
/// the flow gives up, so a short break in the network does not end the
/// request.
const UNREACHABLE_CHECKS: u32 = 6;

/// The state of a recovery.
pub struct Flow {
    view: View,
    problem: Option<Problem>,
    current_phase: usize,
    /// The number of the latest scan or connection attempt.
    network_task_number: u32,
    automatic_rescans: u32,
    /// The number of the latest request. Results of earlier ones are
    /// dropped.
    request_number: u32,
    check_interval: Duration,
    unreachable_checks: u32,
    /// The serial number of the device, which the code view shows.
    serial_number: String,
    /// The address of the recovery service, as the installer wrote it or
    /// the person typed it.
    service_address: String,
}

impl Default for Flow {
    fn default() -> Self {
        Self::new()
    }
}

impl Flow {
    pub fn new() -> Self {
        Flow {
            view: View::Start,
            problem: None,
            current_phase: 0,
            network_task_number: 0,
            automatic_rescans: 0,
            request_number: 0,
            check_interval: Duration::ZERO,
            unreachable_checks: 0,
            serial_number: String::new(),
            service_address: String::new(),
        }
    }

    /// Looks for the EFI partition of the device and a saved request on it
    /// before anything is offered.
    pub fn start(&mut self) -> FlowTask {
        self.view = View::FindingDevice;
        FlowTask::FindDevicePartitions
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// The chosen problem and the index of its current phase.
    pub fn progress(&self) -> Option<(Problem, usize)> {
        self.problem.map(|problem| (problem, self.current_phase))
    }

    /// Takes the partition as the EFI partition of the device and looks for
    /// a saved request on it. The code view shows the serial number its
    /// bundle claims.
    fn use_device_partition(&mut self, partition: DevicePartition) -> FlowTask {
        self.serial_number = partition.serial_number;
        self.view = View::FindingSavedRequest;
        FlowTask::UseDevicePartition { device: partition.device }
    }

    fn show_service_view(&mut self, address_failure: Option<RecoveryFailure>) {
        self.view = View::Service {
            address: self.service_address.clone(),
            address_failure,
            plain_http: false,
            warning_accepted: false,
        };
    }

    /// Goes on with the service: continues a saved request, or asks for the
    /// code.
    fn use_recovery_service(&mut self) -> Option<FlowTask> {
        let problem = self.problem?;
        self.request_number += 1;
        self.view = View::Requesting;
        Some(FlowTask::ResumeSavedRequest {
            request_number: self.request_number,
            problem,
            address: self.service_address.clone(),
        })
    }

    fn show_code_view(&mut self, refusal: Option<CodeRefusal>) {
        self.view = View::EnterCode {
            serial_number: self.serial_number.clone(),
            refusal,
        };
    }

    /// Shows what the firmware setup must clear and what the person can do
    /// about it.
    fn show_firmware_setup(&mut self, state: FirmwareState) {
        let tpm_needs_clear = matches!(
            state.readiness,
            FirmwareReadiness::TpmNotCleared
                | FirmwareReadiness::NothingCleared
        );
        let mut actions = vec![FirmwareSetupAction::OpenFirmwareSetup];
        if tpm_needs_clear && state.tpm_clear_requestable {
            actions.push(FirmwareSetupAction::RequestTpmClear);
        }
        actions.push(FirmwareSetupAction::Back);
        self.view = View::FirmwareSetup { readiness: state.readiness, actions };
    }

    fn show_phases_of(&mut self, problem: Problem) {
        self.problem = Some(problem);
        self.current_phase = 0;
        self.view = View::Phases;
    }

    /// Starts the current phase of the chosen problem.
    fn start_phase(&mut self) -> Option<FlowTask> {
        let problem = self.problem?;
        let Some(phase) = problem.phases().get(self.current_phase) else {
            self.view = View::Notice(Notice::Finished);
            return None;
        };
        match phase {
            Phase::PrepareFirmware => {
                self.view = View::CheckingFirmware;
                Some(FlowTask::CheckFirmware)
            }
            Phase::ConnectNetwork => {
                self.automatic_rescans = 0;
                self.view = View::CheckingConnection;
                Some(FlowTask::CheckNetworkConnection)
            }
            Phase::EnterCode => {
                self.show_service_view(None);
                None
            }
            Phase::Repair => {
                self.view = View::Repairing;
                Some(FlowTask::RepairVault {
                    request_number: self.request_number,
                    problem,
                })
            }
            Phase::ResetCommandLine => {
                self.view = View::Notice(Notice::StepNotAvailable);
                None
            }
        }
    }

    /// Starts a scan that supersedes any earlier scan or connection.
    fn scan_networks(&mut self) -> Option<FlowTask> {
        self.network_task_number += 1;
        self.view = View::Networks { networks: Vec::new(), scanning: true };
        Some(FlowTask::ScanNetworks {
            network_task_number: self.network_task_number,
        })
    }

    /// Starts a connection that supersedes any earlier scan or connection.
    fn connect_to_network(
        &mut self,
        network: WirelessNetwork,
        passphrase: Option<Passphrase>,
    ) -> Option<FlowTask> {
        self.network_task_number += 1;
        self.view = View::Connecting { network_name: network.name };
        Some(FlowTask::ConnectNetwork {
            network_task_number: self.network_task_number,
            access_point_address: network.access_point_address,
            passphrase,
        })
    }

    /// Marks the current phase done and shows the phases again, or the end.
    fn finish_phase(&mut self) {
        let Some(problem) = self.problem else {
            self.view = View::Start;
            return;
        };
        self.current_phase += 1;
        self.view = if self.current_phase < problem.phases().len() {
            View::Phases
        } else {
            View::Notice(Notice::Finished)
        };
    }

    /// Returns to the phases from the views that lead back to them. Work
    /// they started may still end, and its result is dropped then.
    fn return_to_phases(&mut self) -> Option<FlowTask> {
        if matches!(
            self.view,
            View::CheckingConnection
                | View::CheckingFirmware
                | View::FirmwareSetup { .. }
                | View::Networks { .. }
                | View::Service { .. }
                | View::Requesting
                | View::EnterCode { .. }
                | View::Notice(_)
        ) {
            self.view = View::Phases;
        }
        None
    }
}
