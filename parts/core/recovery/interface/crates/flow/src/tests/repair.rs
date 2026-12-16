//! The repair phase and the end of a recovery.

use super::*;

#[test]
fn the_repair_phase_repairs_with_the_key_of_the_request() {
    let mut flow = at_repair();
    let task = flow.proceed_from_view();
    assert_eq!(
        task,
        Some(FlowTask::RepairVault {
            request_number: 2,
            problem: Problem::ForgottenPin
        })
    );
    assert_eq!(flow.view(), &View::Repairing);
}

#[test]
fn a_repaired_device_restarts_from_the_last_notice() {
    let mut flow = at_repair();
    flow.proceed_from_view();
    flow.receive_task_result(TaskResult::VaultRepaired { result: Ok(()) });
    assert_eq!(flow.view(), &View::Notice(Notice::Finished));
    let task = flow.proceed_from_view();
    assert_eq!(task, Some(FlowTask::Restart));
}

#[test]
fn a_failed_repair_can_be_tried_again() {
    let mut flow = at_repair();
    flow.proceed_from_view();
    let failure = RepairFailure::Failed("Unlocking failed".into());
    flow.receive_task_result(TaskResult::VaultRepaired {
        result: Err(failure.clone()),
    });
    assert_eq!(flow.view(), &View::Notice(Notice::RepairFailed(failure)));
    flow.proceed_from_view();
    assert_eq!(
        flow.proceed_from_view(),
        Some(FlowTask::RepairVault {
            request_number: 2,
            problem: Problem::ForgottenPin
        })
    );
}

#[test]
fn a_repaired_vault_ends_the_request() {
    let mut flow = at_repair();
    flow.proceed_from_view();
    let task =
        flow.receive_task_result(TaskResult::VaultRepaired { result: Ok(()) });
    assert_eq!(task, Some(FlowTask::EndKeyRequest { request_number: 2 }));
}
