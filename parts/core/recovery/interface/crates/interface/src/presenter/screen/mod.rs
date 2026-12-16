//! What each view of the flow shows, as kinds and values that the window
//! turns into the texts of the selected language, and what a choice in a
//! view means.

mod choices;
mod key_request;
mod network;
mod notice;
mod phases;

use flow::{FirmwareSetupAction, Problem, View};
use services::recovery_service::RecoveryFailure;

use crate::{
    BusyKind, ButtonKind, CodeRefusalKind, FirmwareActionKind,
    FirmwareReadiness, NetworkItem, NoticeKind, PartitionItem, PhaseItem,
    ProblemKind, RecoveryFailureKind, ViewKind,
};

/// What a view shows.
#[derive(Debug, PartialEq)]
pub struct Screen {
    pub kind: ViewKind,
    /// How many items the arrow keys move between.
    pub choice_count: usize,
    pub content: ScreenContent,
}

/// What a view shows beside its texts.
#[derive(Debug, PartialEq)]
pub enum ScreenContent {
    Start {
        problems: Vec<ProblemKind>,
        buttons: Vec<ButtonKind>,
    },
    Partitions(Vec<PartitionItem>),
    FirmwareSetup {
        readiness: FirmwareReadiness,
        actions: Vec<FirmwareActionKind>,
    },
    Phases {
        problem: ProblemKind,
        items: Vec<PhaseItem>,
        buttons: Vec<ButtonKind>,
    },
    Busy {
        busy: BusyKind,
        network_name: String,
    },
    Networks(Vec<NetworkItem>),
    Passphrase {
        network_name: String,
    },
    CodeEntry {
        serial_number: String,
        refusal: CodeRefusalKind,
        failure: RecoveryFailureKind,
    },
    Service {
        address: String,
        failure: RecoveryFailureKind,
        plain_http: bool,
        warning_accepted: bool,
    },
    Waiting {
        /// The place in the queue, 0 while unknown.
        queue_position: i32,
        buttons: Vec<ButtonKind>,
    },
    Notice {
        notice: NoticeKind,
        failure: RecoveryFailureKind,
        /// The words of the boot trust manager, or the disk of a log.
        detail: String,
        buttons: Vec<ButtonKind>,
    },
}

/// What a place in the lists of a view stands for, such as the restart
/// button after the problems on the start view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Problem(Problem),
    Proceed,
    Back,
    ChangeNetwork,
    Partition(usize),
    Network(usize),
    FirmwareSetupAction(FirmwareSetupAction),
    Restart,
    OpenFirmwareSetup,
    PowerOff,
    SaveLog,
}

/// The screen of a view. The phases view shows the progress, the chosen
/// problem and the index of its current phase.
pub fn screen_of_view(
    view: &View,
    progress: Option<(Problem, usize)>,
) -> Screen {
    match view {
        View::Start => choices::start_screen(),
        View::Phases => phases::phases_screen(progress),
        View::FindingDevice | View::FindingSavedRequest => {
            busy_screen(BusyKind::Starting)
        }
        View::ChoosePartition { partitions } => {
            choices::partitions_screen(partitions)
        }
        View::CheckingConnection => busy_screen(BusyKind::CheckingConnection),
        View::CheckingFirmware => busy_screen(BusyKind::CheckingFirmware),
        View::FirmwareSetup { readiness, actions } => {
            choices::firmware_setup_screen(*readiness, actions)
        }
        View::Networks { scanning: true, .. } => {
            busy_screen(BusyKind::Scanning)
        }
        View::Networks { networks, .. } => network::networks_screen(networks),
        View::Passphrase { network } => {
            network::passphrase_screen(&network.name)
        }
        View::Connecting { network_name } => {
            network::connecting_screen(network_name)
        }
        View::Service {
            address,
            address_failure,
            plain_http,
            warning_accepted,
        } => key_request::service_screen(
            address,
            *address_failure,
            *plain_http,
            *warning_accepted,
        ),
        View::Requesting => busy_screen(BusyKind::Requesting),
        View::EnterCode { serial_number, refusal } => {
            key_request::code_entry_screen(serial_number, *refusal)
        }
        View::WaitingForKey { queue } => {
            key_request::waiting_for_key_screen(*queue)
        }
        View::WaitingForCode => key_request::waiting_for_code_screen(),
        View::Repairing => busy_screen(BusyKind::Repairing),
        View::SavingLog => busy_screen(BusyKind::SavingLog),
        View::Notice(notice) => notice::notice_screen(notice),
    }
}

/// What the person chose with the item at an index of a view.
pub fn choice_at(view: &View, index: usize) -> Option<Choice> {
    match view {
        View::Start => choices::start_choice_at(index),
        View::Phases => phases::phases_choice_at(index),
        View::ChoosePartition { .. } => Some(Choice::Partition(index)),
        View::Networks { scanning: false, .. } => Some(Choice::Network(index)),
        View::WaitingForKey { .. } | View::WaitingForCode => {
            key_request::waiting_choice_at(index)
        }
        View::Notice(_) => notice::notice_choice_at(index),
        View::FirmwareSetup { actions, .. } => {
            actions.get(index).copied().map(Choice::FirmwareSetupAction)
        }
        _ => None,
    }
}

/// A view that waits for work and takes no choice.
fn busy_screen(busy: BusyKind) -> Screen {
    Screen {
        kind: ViewKind::Busy,
        choice_count: 0,
        content: ScreenContent::Busy { busy, network_name: String::new() },
    }
}

/// The button of each choice, in the order a view shows them.
fn button_kinds(choices: &[Choice]) -> Vec<ButtonKind> {
    choices.iter().filter_map(|choice| button_kind(*choice)).collect()
}

fn button_kind(choice: Choice) -> Option<ButtonKind> {
    match choice {
        Choice::Proceed => Some(ButtonKind::Proceed),
        Choice::Back => Some(ButtonKind::Back),
        Choice::ChangeNetwork => Some(ButtonKind::ChangeNetwork),
        Choice::Restart => Some(ButtonKind::Restart),
        Choice::OpenFirmwareSetup => Some(ButtonKind::FirmwareSettings),
        Choice::PowerOff => Some(ButtonKind::PowerOff),
        Choice::SaveLog => Some(ButtonKind::SaveLog),
        _ => None,
    }
}

fn problem_kind(problem: Problem) -> ProblemKind {
    match problem {
        Problem::FullReset => ProblemKind::FullReset,
        Problem::ForgottenPin => ProblemKind::ForgottenPin,
        Problem::CommandLine => ProblemKind::CommandLine,
    }
}

fn recovery_failure_kind(failure: RecoveryFailure) -> RecoveryFailureKind {
    match failure {
        RecoveryFailure::NoBundle => RecoveryFailureKind::NoBundle,
        RecoveryFailure::MalformedAddress => {
            RecoveryFailureKind::MalformedAddress
        }
        RecoveryFailure::Unreachable => RecoveryFailureKind::Unreachable,
        RecoveryFailure::Untrusted => RecoveryFailureKind::Untrusted,
        RecoveryFailure::CodeNotAccepted => {
            RecoveryFailureKind::CodeNotAccepted
        }
        RecoveryFailure::CodeInUse => RecoveryFailureKind::CodeInUse,
        RecoveryFailure::CodeEnded => RecoveryFailureKind::CodeEnded,
        RecoveryFailure::DeviceRefused => RecoveryFailureKind::DeviceRefused,
        RecoveryFailure::NotCancelled => RecoveryFailureKind::NotCancelled,
        RecoveryFailure::Ended => RecoveryFailureKind::Ended,
        RecoveryFailure::KeyServiceFailed => {
            RecoveryFailureKind::KeyServiceFailed
        }
        RecoveryFailure::Failed => RecoveryFailureKind::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_waiting_views_are_busy_and_take_no_choice() {
        let views = [
            (View::FindingSavedRequest, BusyKind::Starting),
            (View::CheckingConnection, BusyKind::CheckingConnection),
            (View::Requesting, BusyKind::Requesting),
            (View::Repairing, BusyKind::Repairing),
            (View::SavingLog, BusyKind::SavingLog),
        ];
        for (view, busy) in views {
            let shown_screen = screen_of_view(&view, None);
            assert_eq!(shown_screen.kind, ViewKind::Busy);
            let content =
                ScreenContent::Busy { busy, network_name: String::new() };
            assert_eq!(shown_screen.content, content);
            assert_eq!(shown_screen.choice_count, 0);
            assert_eq!(choice_at(&view, 0), None);
        }
    }
}
