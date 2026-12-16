//! Shows the recovery flow in the window and turns what the person chose
//! there into flow input.

mod screen;
// A tool of this part, which draws every view without a device.
#[cfg(test)]
#[path = "../../../../tools/draw-views.rs"]
mod views;

use std::cell::RefCell;
use std::rc::Rc;

use flow::{Flow, FlowTask, TaskResult};
use services::network::Passphrase;
use services::support::support_addresses;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::language::select_language_of;
use crate::power;
use crate::task_runner::TaskRunner;
use crate::{PersonInput, RecoveryWindow, ViewState};
use screen::{Choice, Screen, ScreenContent};

/// Whether this build has a root shell beside the interface. The title
/// marks such a build.
const DEBUG: bool = cfg!(feature = "debug");

pub struct Presenter {
    flow: Flow,
    runner: TaskRunner,
}

impl Presenter {
    /// Starts the flow and the work its start asks for. The texts are in
    /// English until the language is read from the EFI partition of the
    /// device.
    pub fn start() -> Self {
        let runner = TaskRunner::new();
        let mut flow = Flow::new();
        runner.run_task(flow.start());
        Presenter { flow, runner }
    }

    /// Shows the flow in the window and acts on its callbacks. The returned
    /// presenter is shared with them.
    pub fn connect(self, window: &RecoveryWindow) -> Rc<RefCell<Presenter>> {
        let state = window.global::<ViewState>();
        state.set_debug(DEBUG);
        state.set_support(support_addresses().join(" ").into());
        self.present_view(window);
        let shared_presenter = Rc::new(RefCell::new(self));

        let input = window.global::<PersonInput>();
        input.on_activate(window_callback(
            window,
            &shared_presenter,
            |presenter, window, index| {
                presenter.activate_choice(window, index as usize);
            },
        ));
        let back = window_callback(
            window,
            &shared_presenter,
            |presenter, window, ()| {
                let task = presenter.flow.go_back_from_view();
                presenter.run_task_and_show_view(window, task);
            },
        );
        input.on_back(move || back(()));
        let rescan_networks = window_callback(
            window,
            &shared_presenter,
            |presenter, window, ()| {
                let task = presenter.flow.rescan_networks();
                presenter.run_task_and_show_view(window, task);
            },
        );
        input.on_rescan_networks(move || rescan_networks(()));
        input.on_submit_passphrase(window_callback(
            window,
            &shared_presenter,
            |presenter, window, passphrase: slint::SharedString| {
                let passphrase = Passphrase::new(passphrase.into());
                let task = presenter.flow.submit_passphrase(passphrase);
                presenter.run_task_and_show_view(window, task);
            },
        ));
        input.on_submit_code(window_callback(
            window,
            &shared_presenter,
            |presenter, window, code: slint::SharedString| {
                let task = presenter.flow.submit_code(&code);
                presenter.run_task_and_show_view(window, task);
            },
        ));
        input.on_submit_address(window_callback(
            window,
            &shared_presenter,
            |presenter, window, address: slint::SharedString| {
                let task = presenter.flow.submit_address(&address);
                presenter.run_task_and_show_view(window, task);
            },
        ));
        let toggle_warning_accepted = window_callback(
            window,
            &shared_presenter,
            |presenter, window, ()| {
                presenter.flow.toggle_warning_accepted();
                presenter.present_view(window);
            },
        );
        input.on_toggle_warning_accepted(move || toggle_warning_accepted(()));
        shared_presenter
    }

    /// Moves the flow on with the results of the tasks that ended.
    pub fn receive_task_results(&mut self, window: &RecoveryWindow) {
        let mut changed = false;
        while let Some(task_result) = self.runner.next_task_result() {
            // The device was installed with the language of its locale.
            if let TaskResult::DevicePartitionRead { locale, .. } = &task_result
            {
                select_language_of(locale.as_deref());
            }
            if let Some(task) = self.flow.receive_task_result(task_result) {
                self.runner.run_task(task);
            }
            changed = true;
        }
        if changed {
            self.present_view(window);
        }
    }

    /// Runs the task that what the person did asks for, and shows the flow
    /// again.
    fn run_task_and_show_view(
        &mut self,
        window: &RecoveryWindow,
        task: Option<FlowTask>,
    ) {
        if let Some(task) = task {
            self.runner.run_task(task);
        }
        self.present_view(window);
    }

    /// Acts on the item the person chose with Enter or the pointer.
    fn activate_choice(&mut self, window: &RecoveryWindow, index: usize) {
        let Some(choice) = screen::choice_at(self.flow.view(), index) else {
            return;
        };
        let task = match choice {
            Choice::Problem(problem) => {
                self.flow.choose_problem(problem);
                None
            }
            Choice::Proceed => self.flow.proceed_from_view(),
            Choice::Back => self.flow.go_back_from_view(),
            Choice::ChangeNetwork => self.flow.change_network(),
            Choice::Partition(index) => self.flow.choose_partition(index),
            Choice::Network(index) => self.flow.select_network(index),
            Choice::FirmwareSetupAction(action) => {
                self.flow.take_firmware_setup_action(action)
            }
            Choice::Restart => return power::restart(),
            Choice::OpenFirmwareSetup => return power::open_firmware_setup(),
            Choice::PowerOff => return power::power_off(),
            Choice::SaveLog => self.flow.save_log(),
        };
        self.run_task_and_show_view(window, task);
    }

    fn present_view(&self, window: &RecoveryWindow) {
        let screen =
            screen::screen_of_view(self.flow.view(), self.flow.progress());
        show_screen(window, screen);
    }
}

/// Shows a screen in the window.
fn show_screen(window: &RecoveryWindow, screen: Screen) {
    let state = window.global::<ViewState>();
    match screen.content {
        ScreenContent::Start { problems, buttons } => {
            state.set_problems(list_model(problems));
            state.set_buttons(list_model(buttons));
        }
        ScreenContent::Partitions(items) => {
            state.set_partitions(list_model(items))
        }
        ScreenContent::FirmwareSetup { readiness, actions } => {
            state.set_firmware_readiness(readiness);
            state.set_firmware_actions(list_model(actions));
        }
        ScreenContent::Phases { problem, items, buttons } => {
            state.set_problem(problem);
            state.set_phases(list_model(items));
            state.set_buttons(list_model(buttons));
        }
        ScreenContent::Busy { busy, network_name } => {
            state.set_busy(busy);
            state.set_network_name(network_name.into());
        }
        ScreenContent::Networks(items) => state.set_networks(list_model(items)),
        ScreenContent::Passphrase { network_name } => {
            state.set_network_name(network_name.into())
        }
        ScreenContent::CodeEntry { serial_number, refusal, failure } => {
            state.set_serial_number(serial_number.into());
            state.set_code_refusal(refusal);
            state.set_recovery_failure(failure);
        }
        ScreenContent::Service {
            address,
            failure,
            plain_http,
            warning_accepted,
        } => {
            state.set_address(address.into());
            state.set_recovery_failure(failure);
            state.set_plain_http(plain_http);
            state.set_warning_accepted(warning_accepted);
        }
        ScreenContent::Waiting { queue_position, buttons } => {
            state.set_queue_position(queue_position);
            state.set_buttons(list_model(buttons));
        }
        ScreenContent::Notice { notice, failure, detail, buttons } => {
            state.set_notice(notice);
            state.set_recovery_failure(failure);
            state.set_notice_detail(detail.into());
            state.set_buttons(list_model(buttons));
        }
    }

    // A new view starts at its first item with the passphrase hidden. A
    // refresh of the same view keeps what the person chose.
    if state.get_view() != screen.kind {
        state.set_selected(0);
        state.set_passphrase_shown(false);
    }
    state.set_view(screen.kind);
    state.set_choice_count(screen.choice_count as i32);
}

/// A window callback that runs an action on the shared presenter, while
/// the window is there.
fn window_callback<A, F: Fn(&mut Presenter, &RecoveryWindow, A)>(
    window: &RecoveryWindow,
    presenter: &Rc<RefCell<Presenter>>,
    action: F,
) -> impl Fn(A) + use<A, F> {
    let weak_window = window.as_weak();
    let presenter = Rc::clone(presenter);
    move |argument| {
        if let Some(window) = weak_window.upgrade() {
            action(&mut presenter.borrow_mut(), &window, argument);
        }
    }
}

fn list_model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}
