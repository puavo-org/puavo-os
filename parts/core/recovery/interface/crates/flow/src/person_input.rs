//! What the person does in the views, and the tasks that follow from it.

use services::network::{Passphrase, Security};
use services::recovery_service::{RecoveryCode, is_plain_http};

use crate::{
    CodeRefusal, FirmwareSetupAction, Flow, FlowTask, Notice, Phase, Problem,
    View,
};

impl Flow {
    /// Chooses what to fix on the start view.
    pub fn choose_problem(&mut self, problem: Problem) {
        if self.view == View::Start {
            self.show_phases_of(problem);
        }
    }

    /// Takes the partition at a place in the list as the EFI partition of
    /// the device.
    pub fn choose_partition(&mut self, index: usize) -> Option<FlowTask> {
        let View::ChoosePartition { partitions } = &self.view else {
            return None;
        };
        let partition = partitions.get(index)?.clone();
        Some(self.use_device_partition(partition))
    }

    /// Chooses another network from the phases, once the network phase is
    /// done. The phases go on from the network phase again.
    pub fn change_network(&mut self) -> Option<FlowTask> {
        let (problem, current_phase) = self.progress()?;
        if self.view != View::Phases || !problem.connects_before(current_phase)
        {
            return None;
        }
        self.current_phase = problem
            .phases()
            .iter()
            .position(|phase| *phase == Phase::ConnectNetwork)?;
        self.automatic_rescans = 0;
        self.scan_networks()
    }

    /// Goes on from the view: starts the next phase, scans again after a
    /// failed connection, and at the end restarts. Elsewhere it returns to
    /// the phases.
    pub fn proceed_from_view(&mut self) -> Option<FlowTask> {
        match self.view {
            View::Phases => self.start_phase(),
            // The start view offers the restart and the power off.
            View::Notice(
                Notice::NoDevicePartition
                | Notice::LogSaved { .. }
                | Notice::LogNotSaved(_),
            ) => {
                self.view = View::Start;
                None
            }
            View::Notice(
                Notice::ConnectFailed(_) | Notice::EnterpriseNotSupported,
            ) => self.scan_networks(),
            // The repairs take effect only in the next boot.
            View::Notice(Notice::Finished) => Some(FlowTask::Restart),
            _ => self.return_to_phases(),
        }
    }

    /// Goes back one step. Leaving the queue cancels the request, and after
    /// the cancel the same code joins again.
    pub fn go_back_from_view(&mut self) -> Option<FlowTask> {
        match self.view {
            View::Notice(Notice::LogSaved { .. } | Notice::LogNotSaved(_)) => {
                self.view = View::Start;
                None
            }
            View::Phases => {
                self.problem = None;
                self.view = View::Start;
                None
            }
            View::Passphrase { .. } | View::Connecting { .. } => {
                self.scan_networks()
            }
            View::WaitingForKey { .. } | View::WaitingForCode => {
                self.view = View::Requesting;
                Some(FlowTask::CancelKeyRequest {
                    request_number: self.request_number,
                })
            }
            _ => self.return_to_phases(),
        }
    }

    /// Joins the queue with the code typed in the code view.
    pub fn submit_code(&mut self, text: &str) -> Option<FlowTask> {
        if !matches!(self.view, View::EnterCode { .. }) {
            return None;
        }
        let problem = self.problem?;
        let Some(code) = RecoveryCode::parse(text) else {
            self.show_code_view(Some(CodeRefusal::Malformed));
            return None;
        };
        self.request_number += 1;
        self.view = View::Requesting;
        Some(FlowTask::JoinQueue {
            request_number: self.request_number,
            problem,
            code,
            address: self.service_address.clone(),
        })
    }

    /// Goes on with the service at the typed address. A plain HTTP address
    /// first shows the warning, and goes on once the box is ticked.
    pub fn submit_address(&mut self, text: &str) -> Option<FlowTask> {
        let View::Service { warning_accepted, .. } = self.view else {
            return None;
        };
        let address = text.trim();
        // A tick counts only for the address it was given for, so an
        // address edited after the tick shows the warning again.
        let accepted = warning_accepted && address == self.service_address;
        self.service_address = address.to_string();
        if is_plain_http(address) && !accepted {
            self.view = View::Service {
                address: self.service_address.clone(),
                address_failure: None,
                plain_http: true,
                warning_accepted: false,
            };
            return None;
        }
        self.use_recovery_service()
    }

    /// Ticks or clears the box that the person accepts a service over plain
    /// HTTP.
    pub fn toggle_warning_accepted(&mut self) {
        if let View::Service { plain_http: true, warning_accepted, .. } =
            &mut self.view
        {
            *warning_accepted = !*warning_accepted;
        }
    }

    /// Scans for networks again from the network list.
    pub fn rescan_networks(&mut self) -> Option<FlowTask> {
        if !matches!(self.view, View::Networks { scanning: false, .. }) {
            return None;
        }
        self.automatic_rescans = 0;
        self.scan_networks()
    }

    /// Joins the network at a place in the list, or asks its passphrase.
    pub fn select_network(&mut self, index: usize) -> Option<FlowTask> {
        let View::Networks { networks, scanning: false } = &self.view else {
            return None;
        };
        let network = networks.get(index)?.clone();
        match network.security {
            Security::Open => self.connect_to_network(network, None),
            Security::Personal => {
                self.view = View::Passphrase { network };
                None
            }
            Security::Enterprise => {
                self.view = View::Notice(Notice::EnterpriseNotSupported);
                None
            }
        }
    }

    /// Joins the network whose passphrase is asked.
    pub fn submit_passphrase(
        &mut self,
        passphrase: Passphrase,
    ) -> Option<FlowTask> {
        let View::Passphrase { network } = &self.view else {
            return None;
        };
        let network = network.clone();
        self.connect_to_network(network, Some(passphrase))
    }

    /// Takes one of the actions the firmware setup view offers.
    pub fn take_firmware_setup_action(
        &mut self,
        action: FirmwareSetupAction,
    ) -> Option<FlowTask> {
        let View::FirmwareSetup { actions, .. } = &self.view else {
            return None;
        };
        if !actions.contains(&action) {
            return None;
        }
        match action {
            FirmwareSetupAction::OpenFirmwareSetup => {
                Some(FlowTask::OpenFirmwareSetup)
            }
            FirmwareSetupAction::RequestTpmClear => {
                Some(FlowTask::RequestTpmClear)
            }
            FirmwareSetupAction::Back => self.go_back_from_view(),
        }
    }

    /// Saves the log to a USB stick from the start view.
    pub fn save_log(&mut self) -> Option<FlowTask> {
        if self.view != View::Start {
            return None;
        }
        self.view = View::SavingLog;
        Some(FlowTask::SaveLog { serial_number: self.serial_number.clone() })
    }
}
