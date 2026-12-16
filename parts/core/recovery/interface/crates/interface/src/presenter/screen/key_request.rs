//! The views of the key request: the address of the service, the code and
//! the queue.

use flow::CodeRefusal;
use services::recovery_service::{QueuePlace, RecoveryFailure};

use super::{
    Choice, Screen, ScreenContent, button_kinds, recovery_failure_kind,
};
use crate::{CodeRefusalKind, RecoveryFailureKind, ViewKind};

/// The request waits also while the device is off, so the waiting views
/// offer to turn it off.
const WAITING_BUTTONS: [Choice; 2] = [Choice::Back, Choice::PowerOff];

pub fn service_screen(
    address: &str,
    failure: Option<RecoveryFailure>,
    plain_http: bool,
    warning_accepted: bool,
) -> Screen {
    Screen {
        kind: ViewKind::Service,
        choice_count: 0,
        content: ScreenContent::Service {
            address: address.into(),
            failure: failure
                .map(recovery_failure_kind)
                .unwrap_or(RecoveryFailureKind::None),
            plain_http,
            warning_accepted,
        },
    }
}

pub fn code_entry_screen(
    serial_number: &str,
    refusal: Option<CodeRefusal>,
) -> Screen {
    let (refusal, failure) = match refusal {
        None => (CodeRefusalKind::None, RecoveryFailureKind::None),
        Some(CodeRefusal::Malformed) => {
            (CodeRefusalKind::Malformed, RecoveryFailureKind::None)
        }
        Some(CodeRefusal::NotAccepted) => {
            (CodeRefusalKind::NotAccepted, RecoveryFailureKind::None)
        }
        Some(CodeRefusal::InUse) => {
            (CodeRefusalKind::InUse, RecoveryFailureKind::None)
        }
        Some(CodeRefusal::Ended) => {
            (CodeRefusalKind::Ended, RecoveryFailureKind::None)
        }
        Some(CodeRefusal::Failed(failure)) => {
            (CodeRefusalKind::Failed, recovery_failure_kind(failure))
        }
    };
    Screen {
        kind: ViewKind::CodeEntry,
        choice_count: 0,
        content: ScreenContent::CodeEntry {
            serial_number: serial_number.into(),
            refusal,
            failure,
        },
    }
}

pub fn waiting_for_key_screen(queue: Option<QueuePlace>) -> Screen {
    let queue_position = queue.map(|place| place.position).unwrap_or(0);
    waiting_screen(ViewKind::WaitingForKey, queue_position)
}

pub fn waiting_for_code_screen() -> Screen {
    waiting_screen(ViewKind::WaitingForCode, 0)
}

pub fn waiting_choice_at(index: usize) -> Option<Choice> {
    WAITING_BUTTONS.get(index).copied()
}

fn waiting_screen(kind: ViewKind, queue_position: u32) -> Screen {
    Screen {
        kind,
        choice_count: WAITING_BUTTONS.len(),
        content: ScreenContent::Waiting {
            queue_position: queue_position.try_into().unwrap_or(i32::MAX),
            buttons: button_kinds(&WAITING_BUTTONS),
        },
    }
}

#[cfg(test)]
mod tests {
    use flow::View;

    use super::super::{choice_at, screen_of_view};
    use super::*;

    #[test]
    fn a_failed_join_is_told_in_the_code_view() {
        let refusal = CodeRefusal::Failed(RecoveryFailure::Unreachable);
        let view = View::EnterCode {
            serial_number: "PF3ABC12".into(),
            refusal: Some(refusal),
        };
        let ScreenContent::CodeEntry { refusal, failure, .. } =
            screen_of_view(&view, None).content
        else {
            panic!("no code entry");
        };
        assert_eq!(refusal, CodeRefusalKind::Failed);
        assert_eq!(failure, RecoveryFailureKind::Unreachable);
    }

    #[test]
    fn the_code_view_shows_the_serial_number_and_why_a_code_was_refused() {
        let view = View::EnterCode {
            serial_number: "PF123456".into(),
            refusal: Some(CodeRefusal::NotAccepted),
        };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.kind, ViewKind::CodeEntry);
        assert_eq!(
            shown_screen.content,
            ScreenContent::CodeEntry {
                serial_number: "PF123456".into(),
                refusal: CodeRefusalKind::NotAccepted,
                failure: RecoveryFailureKind::None,
            }
        );
        assert_eq!(choice_at(&view, 0), None);
    }

    #[test]
    fn a_queued_request_shows_its_place() {
        let place = QueuePlace { position: 3 };
        let view = View::WaitingForKey { queue: Some(place) };
        let shown_screen = screen_of_view(&view, None);
        assert_eq!(shown_screen.kind, ViewKind::WaitingForKey);
        let ScreenContent::Waiting { queue_position, .. } =
            shown_screen.content
        else {
            panic!("no waiting");
        };
        assert_eq!(queue_position, 3);
    }

    #[test]
    fn the_waiting_views_may_go_back_or_power_off() {
        let views = [View::WaitingForKey { queue: None }, View::WaitingForCode];
        for view in views {
            assert_eq!(screen_of_view(&view, None).choice_count, 2);
            assert_eq!(choice_at(&view, 0), Some(Choice::Back));
            assert_eq!(choice_at(&view, 1), Some(Choice::PowerOff));
        }
    }
}
