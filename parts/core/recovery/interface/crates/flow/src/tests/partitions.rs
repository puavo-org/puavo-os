//! The start: the EFI partition of the device, the saved request and the
//! problems.

use super::*;

#[test]
fn choosing_a_problem_shows_its_phases() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::ForgottenPin);
    assert_phase(&flow, Problem::ForgottenPin, 0);
}

#[test]
fn without_a_saved_request_the_start_is_offered() {
    let flow = started_flow();
    assert_eq!(flow.view(), &View::Start);
}

#[test]
fn the_command_line_reset_is_not_available_yet() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::CommandLine);
    flow.proceed_from_view();
    assert_eq!(flow.view(), &View::Notice(Notice::StepNotAvailable));
}

#[test]
fn the_one_partition_of_a_device_is_taken_without_asking() {
    let mut flow = Flow::new();
    flow.start();
    let task = flow.receive_task_result(TaskResult::DevicePartitionsFound {
        partitions: vec![partition("vda1", SERIAL_NUMBER)],
    });
    assert_eq!(
        task,
        Some(FlowTask::UseDevicePartition { device: "/dev/vda1".into() })
    );
    assert_eq!(flow.view(), &View::FindingSavedRequest);
}

#[test]
fn several_partitions_of_devices_are_offered_to_choose_from() {
    let mut flow = Flow::new();
    flow.start();
    let partitions =
        vec![partition("sda1", "OTHER"), partition("vda1", SERIAL_NUMBER)];
    let task = flow.receive_task_result(TaskResult::DevicePartitionsFound {
        partitions: partitions.clone(),
    });
    assert_eq!(task, None);
    assert_eq!(flow.view(), &View::ChoosePartition { partitions });

    let task = flow.choose_partition(1);
    assert_eq!(
        task,
        Some(FlowTask::UseDevicePartition { device: "/dev/vda1".into() })
    );
    flow.receive_task_result(TaskResult::DevicePartitionRead {
        problem: None,
        locale: None,
        address: None,
    });
    flow.choose_problem(Problem::ForgottenPin);
    flow.proceed_from_view();
    flow.receive_task_result(TaskResult::NetworkConnectionChecked {
        connected: true,
    });
    use_recovery_service(&mut flow);
    flow.receive_task_result(saved_request_resumed(None));
    assert_eq!(flow.view(), &code_entry_view(None));
}

#[test]
fn without_a_partition_of_a_device_it_is_told_and_the_start_offered() {
    let mut flow = Flow::new();
    flow.start();
    let task = flow.receive_task_result(TaskResult::DevicePartitionsFound {
        partitions: Vec::new(),
    });
    assert_eq!(task, None);
    assert_eq!(flow.view(), &View::Notice(Notice::NoDevicePartition));
    flow.proceed_from_view();
    assert_eq!(flow.view(), &View::Start);
}
