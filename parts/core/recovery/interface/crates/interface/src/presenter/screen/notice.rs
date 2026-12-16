//! The notices the person continues from.

use flow::Notice;
use services::disk::{LogExportFailure, RepairFailure};
use services::network::NetworkFailure;

use super::{
    Choice, Screen, ScreenContent, button_kinds, recovery_failure_kind,
};
use crate::{NoticeKind, RecoveryFailureKind, ViewKind};

const NOTICE_BUTTONS: [Choice; 1] = [Choice::Proceed];

pub fn notice_screen(notice: &Notice) -> Screen {
    let failure = match notice {
        Notice::RecoveryFailed(failure) => recovery_failure_kind(*failure),
        _ => RecoveryFailureKind::None,
    };
    let detail = match notice {
        Notice::RepairFailed(RepairFailure::Failed(message)) => message.clone(),
        Notice::LogSaved { disk } => disk.clone(),
        _ => String::new(),
    };
    Screen {
        kind: ViewKind::Notice,
        choice_count: NOTICE_BUTTONS.len(),
        content: ScreenContent::Notice {
            notice: notice_kind(notice),
            failure,
            detail,
            buttons: button_kinds(&NOTICE_BUTTONS),
        },
    }
}

pub fn notice_choice_at(index: usize) -> Option<Choice> {
    NOTICE_BUTTONS.get(index).copied()
}

fn notice_kind(notice: &Notice) -> NoticeKind {
    match notice {
        Notice::NoDevicePartition => NoticeKind::NoDevicePartition,
        Notice::StepNotAvailable => NoticeKind::StepNotAvailable,
        Notice::EnterpriseNotSupported => NoticeKind::EnterpriseNotSupported,
        Notice::ScanFailed => NoticeKind::ScanFailed,
        Notice::ConnectFailed(NetworkFailure::Refused) => {
            NoticeKind::NetworkRefused
        }
        Notice::ConnectFailed(NetworkFailure::NoAnswer) => {
            NoticeKind::NetworkNoAnswer
        }
        Notice::ConnectFailed(NetworkFailure::Failed) => {
            NoticeKind::NetworkFailed
        }
        Notice::RecoveryFailed(_) => NoticeKind::RecoveryFailed,
        Notice::RepairFailed(RepairFailure::NoKey) => NoticeKind::RepairNoKey,
        Notice::RepairFailed(RepairFailure::SecureBootDisabled) => {
            NoticeKind::RepairSecureBootDisabled
        }
        Notice::RepairFailed(RepairFailure::TpmNotWorking) => {
            NoticeKind::RepairTpmNotWorking
        }
        Notice::RepairFailed(RepairFailure::Failed(_)) => {
            NoticeKind::RepairFailed
        }
        Notice::Finished => NoticeKind::Finished,
        Notice::LogSaved { .. } => NoticeKind::LogSaved,
        Notice::LogNotSaved(LogExportFailure::NoUsbStick) => {
            NoticeKind::LogNoUsbStick
        }
        Notice::LogNotSaved(LogExportFailure::StickNotUnmounted) => {
            NoticeKind::LogNotUnmounted
        }
        Notice::LogNotSaved(LogExportFailure::Failed) => {
            NoticeKind::LogNotSaved
        }
    }
}

#[cfg(test)]
mod tests {
    use flow::View;
    use services::recovery_service::RecoveryFailure;

    use super::super::{choice_at, screen_of_view};
    use super::*;

    #[test]
    fn a_notice_shows_its_failure_and_continues() {
        let failure = RecoveryFailure::Unreachable;
        let view = View::Notice(Notice::RecoveryFailed(failure));
        let ScreenContent::Notice { notice, failure, .. } =
            screen_of_view(&view, None).content
        else {
            panic!("no notice");
        };
        assert_eq!(notice, NoticeKind::RecoveryFailed);
        assert_eq!(failure, RecoveryFailureKind::Unreachable);
        assert_eq!(choice_at(&view, 0), Some(Choice::Proceed));
    }

    #[test]
    fn a_failed_repair_shows_what_the_boot_trust_manager_told() {
        let failure = RepairFailure::Failed("Unlocking failed".into());
        let view = View::Notice(Notice::RepairFailed(failure));
        let ScreenContent::Notice { notice, detail, .. } =
            screen_of_view(&view, None).content
        else {
            panic!("no notice");
        };
        assert_eq!(notice, NoticeKind::RepairFailed);
        assert_eq!(detail, "Unlocking failed");
    }
}
