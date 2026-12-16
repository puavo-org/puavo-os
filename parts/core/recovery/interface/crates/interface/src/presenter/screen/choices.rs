//! The views that list choices: the start, the partitions of several
//! devices and the firmware setup.

use flow::{FirmwareSetupAction, Problem};
use services::disk::{self, DevicePartition};

use super::{Choice, Screen, ScreenContent, button_kinds, problem_kind};
use crate::{FirmwareActionKind, FirmwareReadiness, PartitionItem, ViewKind};

/// The problems on the start view, in their order on the screen, and the
/// buttons after them.
const START_PROBLEMS: [Problem; 3] =
    [Problem::FullReset, Problem::ForgottenPin, Problem::CommandLine];
const START_BUTTONS: [Choice; 4] = [
    Choice::Restart,
    Choice::OpenFirmwareSetup,
    Choice::PowerOff,
    Choice::SaveLog,
];

pub fn start_screen() -> Screen {
    Screen {
        kind: ViewKind::Start,
        choice_count: START_PROBLEMS.len() + START_BUTTONS.len(),
        content: ScreenContent::Start {
            problems: START_PROBLEMS.map(problem_kind).to_vec(),
            buttons: button_kinds(&START_BUTTONS),
        },
    }
}

pub fn start_choice_at(index: usize) -> Option<Choice> {
    match START_PROBLEMS.get(index) {
        Some(problem) => Some(Choice::Problem(*problem)),
        None => START_BUTTONS.get(index - START_PROBLEMS.len()).copied(),
    }
}

/// The partitions as the person tells the devices apart: by the serial
/// number and the disk.
pub fn partitions_screen(partitions: &[DevicePartition]) -> Screen {
    Screen {
        kind: ViewKind::Partitions,
        choice_count: partitions.len(),
        content: ScreenContent::Partitions(
            partitions
                .iter()
                .map(|partition| PartitionItem {
                    serial_number: partition.serial_number.as_str().into(),
                    disk: partition.disk.as_str().into(),
                })
                .collect(),
        ),
    }
}

pub fn firmware_setup_screen(
    readiness: disk::FirmwareReadiness,
    actions: &[FirmwareSetupAction],
) -> Screen {
    Screen {
        kind: ViewKind::FirmwareSetup,
        choice_count: actions.len(),
        content: ScreenContent::FirmwareSetup {
            readiness: firmware_readiness(readiness),
            actions: actions
                .iter()
                .map(|action| action_kind(*action))
                .collect(),
        },
    }
}

fn firmware_readiness(readiness: disk::FirmwareReadiness) -> FirmwareReadiness {
    match readiness {
        disk::FirmwareReadiness::Ready => FirmwareReadiness::Ready,
        disk::FirmwareReadiness::KeysNotCleared => {
            FirmwareReadiness::KeysNotCleared
        }
        disk::FirmwareReadiness::TpmNotCleared => {
            FirmwareReadiness::TpmNotCleared
        }
        disk::FirmwareReadiness::NothingCleared => {
            FirmwareReadiness::NothingCleared
        }
    }
}

fn action_kind(action: FirmwareSetupAction) -> FirmwareActionKind {
    match action {
        FirmwareSetupAction::OpenFirmwareSetup => {
            FirmwareActionKind::OpenFirmwareSetup
        }
        FirmwareSetupAction::RequestTpmClear => {
            FirmwareActionKind::RequestTpmClear
        }
        FirmwareSetupAction::Back => FirmwareActionKind::Back,
    }
}

#[cfg(test)]
mod tests {
    use flow::View;

    use super::super::{choice_at, screen_of_view};
    use super::*;

    #[test]
    fn the_start_view_lists_the_problems_then_the_buttons() {
        let view = View::Start;
        assert_eq!(screen_of_view(&view, None).choice_count, 7);
        let first = Choice::Problem(Problem::FullReset);
        assert_eq!(choice_at(&view, 0), Some(first));
        let second = Choice::Problem(Problem::ForgottenPin);
        assert_eq!(choice_at(&view, 1), Some(second));
        assert_eq!(choice_at(&view, 3), Some(Choice::Restart));
        assert_eq!(choice_at(&view, 4), Some(Choice::OpenFirmwareSetup));
        assert_eq!(choice_at(&view, 5), Some(Choice::PowerOff));
        assert_eq!(choice_at(&view, 6), Some(Choice::SaveLog));
    }

    #[test]
    fn several_partitions_show_their_serial_numbers_and_disks() {
        let partitions = vec![
            DevicePartition {
                device: "/dev/sda1".into(),
                serial_number: "OTHER".into(),
                disk: "USB stick, 16 GB, sda".into(),
            },
            DevicePartition {
                device: "/dev/nvme0n1p1".into(),
                serial_number: "PF3ABC12".into(),
                disk: "SAMSUNG, 512 GB, nvme0n1".into(),
            },
        ];
        let view = View::ChoosePartition { partitions };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.choice_count, 2);
        let ScreenContent::Partitions(items) = shown_screen.content else {
            panic!("no partitions");
        };
        assert_eq!(items[1].serial_number, "PF3ABC12");
        assert_eq!(items[1].disk, "SAMSUNG, 512 GB, nvme0n1");
        assert_eq!(choice_at(&view, 1), Some(Choice::Partition(1)));
    }

    #[test]
    fn the_firmware_setup_lists_the_actions_of_the_flow() {
        let actions = vec![
            FirmwareSetupAction::OpenFirmwareSetup,
            FirmwareSetupAction::RequestTpmClear,
            FirmwareSetupAction::Back,
        ];
        let view = View::FirmwareSetup {
            readiness: disk::FirmwareReadiness::NothingCleared,
            actions,
        };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.kind, ViewKind::FirmwareSetup);
        assert_eq!(shown_screen.choice_count, 3);
        let ScreenContent::FirmwareSetup { readiness, .. } =
            shown_screen.content
        else {
            panic!("no firmware setup");
        };
        assert_eq!(readiness, FirmwareReadiness::NothingCleared);
        let open =
            Choice::FirmwareSetupAction(FirmwareSetupAction::OpenFirmwareSetup);
        assert_eq!(choice_at(&view, 0), Some(open));
        let back = Choice::FirmwareSetupAction(FirmwareSetupAction::Back);
        assert_eq!(choice_at(&view, 2), Some(back));
        assert_eq!(choice_at(&view, 3), None);
    }
}
