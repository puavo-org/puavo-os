//! The firmware phase of a full reset.

use super::*;

#[test]
fn a_full_reset_starts_by_checking_the_firmware() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::FullReset);
    let task = flow.proceed_from_view();
    assert_eq!(task, Some(FlowTask::CheckFirmware));
    assert_eq!(flow.view(), &View::CheckingFirmware);

    flow.receive_task_result(firmware_checked(FirmwareReadiness::Ready, false));
    assert_phase(&flow, Problem::FullReset, 1);
}

#[test]
fn a_firmware_that_must_clear_something_tells_what_and_waits() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::FullReset);
    flow.proceed_from_view();
    flow.receive_task_result(firmware_checked(
        FirmwareReadiness::TpmNotCleared,
        true,
    ));
    assert!(matches!(flow.view(), View::FirmwareSetup { .. }));

    let View::FirmwareSetup { actions, .. } = flow.view() else {
        panic!("no firmware setup");
    };
    let expected = [
        FirmwareSetupAction::OpenFirmwareSetup,
        FirmwareSetupAction::RequestTpmClear,
        FirmwareSetupAction::Back,
    ];
    assert_eq!(actions, &expected);

    let task =
        flow.take_firmware_setup_action(FirmwareSetupAction::OpenFirmwareSetup);
    assert_eq!(task, Some(FlowTask::OpenFirmwareSetup));
    let task =
        flow.take_firmware_setup_action(FirmwareSetupAction::RequestTpmClear);
    assert_eq!(task, Some(FlowTask::RequestTpmClear));
    let task = flow
        .receive_task_result(TaskResult::TpmClearRequested { result: Ok(()) });
    assert_eq!(task, Some(FlowTask::Restart));
}

#[test]
fn a_tpm_clear_is_offered_only_where_the_firmware_takes_it_and_it_helps() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::FullReset);
    flow.proceed_from_view();
    flow.receive_task_result(firmware_checked(
        FirmwareReadiness::NothingCleared,
        false,
    ));
    let task =
        flow.take_firmware_setup_action(FirmwareSetupAction::RequestTpmClear);
    assert_eq!(task, None);

    flow.go_back_from_view();
    flow.proceed_from_view();
    flow.receive_task_result(firmware_checked(
        FirmwareReadiness::KeysNotCleared,
        true,
    ));
    let View::FirmwareSetup { actions, .. } = flow.view() else {
        panic!("no firmware setup");
    };
    let expected =
        [FirmwareSetupAction::OpenFirmwareSetup, FirmwareSetupAction::Back];
    assert_eq!(actions, &expected);
}

#[test]
fn a_saved_full_reset_continues_as_a_full_reset() {
    let mut flow = Flow::new();
    flow.start();
    flow.receive_task_result(TaskResult::DevicePartitionsFound {
        partitions: vec![partition("vda1", SERIAL_NUMBER)],
    });
    flow.receive_task_result(TaskResult::DevicePartitionRead {
        problem: Some(Problem::FullReset),
        locale: None,
        address: None,
    });
    assert_phase(&flow, Problem::FullReset, 0);
}

#[test]
fn a_failed_tpm_clear_request_is_told() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::FullReset);
    flow.proceed_from_view();
    flow.receive_task_result(firmware_checked(
        FirmwareReadiness::TpmNotCleared,
        true,
    ));
    flow.take_firmware_setup_action(FirmwareSetupAction::RequestTpmClear);
    let failure = RepairFailure::Failed("failed to request a TPM clear".into());
    let task = flow.receive_task_result(TaskResult::TpmClearRequested {
        result: Err(failure.clone()),
    });
    assert_eq!(task, None);
    assert_eq!(flow.view(), &View::Notice(Notice::RepairFailed(failure)));
}

#[test]
fn a_full_reset_ends_with_a_restart() {
    let mut flow = Flow::new();
    flow.choose_problem(Problem::FullReset);
    flow.proceed_from_view();
    flow.receive_task_result(firmware_checked(FirmwareReadiness::Ready, false));
    flow.proceed_from_view();
    flow.receive_task_result(TaskResult::NetworkConnectionChecked {
        connected: true,
    });
    use_recovery_service(&mut flow);
    flow.receive_task_result(saved_request_resumed(Some(key_status(
        KeyProgress::KeyReceived,
    ))));
    assert_eq!(
        flow.proceed_from_view(),
        Some(FlowTask::RepairVault {
            request_number: 1,
            problem: Problem::FullReset
        })
    );

    let task =
        flow.receive_task_result(TaskResult::VaultRepaired { result: Ok(()) });
    assert_eq!(task, Some(FlowTask::EndKeyRequest { request_number: 1 }));
    assert_eq!(flow.view(), &View::Notice(Notice::Finished));
    let last_task = flow.proceed_from_view();
    assert_eq!(last_task, Some(FlowTask::Restart));
}
