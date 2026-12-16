//! Saving the log to a USB stick from the start view.

use services::disk::LogExportFailure;

use super::*;

#[test]
fn a_saved_log_tells_its_disk_and_returns_to_the_start() {
    let mut flow = started_flow();

    let task = flow.save_log();
    assert_eq!(
        task,
        Some(FlowTask::SaveLog { serial_number: SERIAL_NUMBER.into() })
    );
    assert_eq!(flow.view(), &View::SavingLog);

    let disk = "SanDisk, 16 GB, sdb".to_string();
    flow.receive_task_result(TaskResult::LogSaved { result: Ok(disk.clone()) });
    assert_eq!(flow.view(), &View::Notice(Notice::LogSaved { disk }));
    flow.proceed_from_view();
    assert_eq!(flow.view(), &View::Start);
}

#[test]
fn a_log_without_a_usb_stick_is_told_and_the_start_offered_again() {
    let mut flow = started_flow();
    flow.save_log();

    let failure = LogExportFailure::NoUsbStick;
    flow.receive_task_result(TaskResult::LogSaved { result: Err(failure) });
    assert_eq!(flow.view(), &View::Notice(Notice::LogNotSaved(failure)));
    flow.go_back_from_view();
    assert_eq!(flow.view(), &View::Start);
}

#[test]
fn the_log_is_saved_only_from_the_start_view() {
    let mut flow = at_network_phase();
    let task = flow.save_log();
    assert_eq!(task, None);
}
