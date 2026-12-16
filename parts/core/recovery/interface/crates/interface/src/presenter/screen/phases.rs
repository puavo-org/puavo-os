//! The phases of the chosen problem.

use std::cmp::Ordering;

use flow::{Phase, Problem};

use super::{Choice, Screen, ScreenContent, button_kinds, problem_kind};
use crate::{PhaseItem, PhaseKind, PhaseState, ProblemKind, ViewKind};

/// Continue and back, and the network change once the network is done.
const PHASES_BUTTONS: [Choice; 3] =
    [Choice::Proceed, Choice::Back, Choice::ChangeNetwork];

pub fn phases_screen(progress: Option<(Problem, usize)>) -> Screen {
    let network_changeable =
        progress.is_some_and(|(problem, current_phase)| {
            problem.connects_before(current_phase)
        });
    let buttons = if network_changeable {
        &PHASES_BUTTONS[..]
    } else {
        &PHASES_BUTTONS[..2]
    };
    Screen {
        kind: ViewKind::Phases,
        choice_count: buttons.len(),
        content: ScreenContent::Phases {
            problem: progress
                .map(|(problem, _)| problem_kind(problem))
                .unwrap_or(ProblemKind::FullReset),
            items: progress
                .map(|(problem, current_phase)| {
                    phase_items(problem, current_phase)
                })
                .unwrap_or_default(),
            buttons: button_kinds(buttons),
        },
    }
}

pub fn phases_choice_at(index: usize) -> Option<Choice> {
    PHASES_BUTTONS.get(index).copied()
}

fn phase_items(problem: Problem, current_phase: usize) -> Vec<PhaseItem> {
    let state = |index: usize| match index.cmp(&current_phase) {
        Ordering::Less => PhaseState::Done,
        Ordering::Equal => PhaseState::Current,
        Ordering::Greater => PhaseState::Waiting,
    };
    problem
        .phases()
        .iter()
        .enumerate()
        .map(|(index, phase)| PhaseItem {
            phase: phase_kind(*phase),
            state: state(index),
        })
        .collect()
}

fn phase_kind(phase: Phase) -> PhaseKind {
    match phase {
        Phase::PrepareFirmware => PhaseKind::PrepareFirmware,
        Phase::ConnectNetwork => PhaseKind::ConnectNetwork,
        Phase::EnterCode => PhaseKind::EnterCode,
        Phase::Repair => PhaseKind::Repair,
        Phase::ResetCommandLine => PhaseKind::ResetCommandLine,
    }
}

#[cfg(test)]
mod tests {
    use flow::View;

    use super::super::{choice_at, screen_of_view};
    use super::*;

    #[test]
    fn the_phases_before_the_current_one_show_as_done() {
        let view = View::Phases;
        let progress = Some((Problem::ForgottenPin, 1));
        let ScreenContent::Phases { items, .. } =
            screen_of_view(&view, progress).content
        else {
            panic!("no phases");
        };
        let states: Vec<PhaseState> =
            items.iter().map(|phase| phase.state).collect();
        let expected =
            [PhaseState::Done, PhaseState::Current, PhaseState::Waiting];
        assert_eq!(states, expected);
        assert_eq!(items[1].phase, PhaseKind::EnterCode);
        assert_eq!(choice_at(&view, 0), Some(Choice::Proceed));
        assert_eq!(choice_at(&view, 1), Some(Choice::Back));
    }

    #[test]
    fn the_network_can_be_changed_once_its_phase_is_done() {
        let view = View::Phases;
        let count = |progress| screen_of_view(&view, progress).choice_count;
        assert_eq!(count(Some((Problem::ForgottenPin, 0))), 2);
        assert_eq!(count(Some((Problem::ForgottenPin, 1))), 3);
        assert_eq!(count(Some((Problem::FullReset, 1))), 2);
        assert_eq!(choice_at(&view, 2), Some(Choice::ChangeNetwork));
    }
}
