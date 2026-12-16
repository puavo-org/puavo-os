//! The service address, the code and the queue of the key request.

use super::*;

#[test]
fn a_plain_address_goes_on_only_with_the_box_ticked() {
    let mut flow = at_code_phase();
    flow.proceed_from_view();
    let task = flow.submit_address(&format!(" {PLAIN_ADDRESS} "));
    assert_eq!(task, None);
    assert!(matches!(
        flow.view(),
        View::Service { plain_http: true, warning_accepted: false, .. }
    ));
    assert_eq!(flow.submit_address(PLAIN_ADDRESS), None);

    flow.toggle_warning_accepted();
    let task = flow.submit_address(PLAIN_ADDRESS);
    assert_eq!(
        task,
        Some(FlowTask::ResumeSavedRequest {
            request_number: 1,
            problem: Problem::ForgottenPin,
            address: PLAIN_ADDRESS.to_string(),
        })
    );
    assert_eq!(flow.view(), &View::Requesting);
}

#[test]
fn an_untrusted_service_is_told_in_the_service_view() {
    let mut flow = at_code_view();
    flow.submit_code("ABCD2345");
    let failure = RecoveryFailure::Untrusted;
    flow.receive_task_result(queue_joined(Err(failure)));
    assert!(matches!(
        flow.view(),
        View::Service { address_failure: Some(shown), plain_http: false, .. }
            if *shown == failure
    ));
}

#[test]
fn without_a_saved_request_the_code_view_shows_the_serial_number() {
    let flow = at_code_view();
    assert_eq!(flow.view(), &code_entry_view(None));
}

#[test]
fn a_typed_code_joins_the_queue_in_the_form_of_the_service() {
    let mut flow = at_code_view();
    let task = flow.submit_code(" abcd 2345 ");
    assert_eq!(
        task,
        Some(FlowTask::JoinQueue {
            request_number: 2,
            problem: Problem::ForgottenPin,
            code: RecoveryCode::parse("ABCD2345").unwrap(),
            address: ADDRESS.to_string(),
        })
    );
    assert_eq!(flow.view(), &View::Requesting);

    let task = flow.receive_task_result(queue_joined(Ok(
        KeyProgress::WaitingForKey(None),
    )));
    assert_eq!(flow.view(), &View::WaitingForKey { queue: None });
    assert_eq!(
        task,
        Some(FlowTask::CheckKeyRequestLater {
            request_number: 2,
            delay: INTERVAL
        })
    );
}

#[test]
fn a_malformed_code_is_told_without_contacting_the_service() {
    let mut flow = at_code_view();
    assert_eq!(flow.submit_code("ABCD 12"), None);
    assert_eq!(flow.view(), &code_entry_view(Some(CodeRefusal::Malformed)));
}

#[test]
fn a_code_the_service_does_not_accept_is_told_in_the_code_view() {
    let mut flow = at_code_view();
    flow.submit_code("ABCD2345");
    let task = flow.receive_task_result(queue_joined(Err(
        RecoveryFailure::CodeNotAccepted,
    )));
    assert_eq!(task, None);
    assert_eq!(flow.view(), &code_entry_view(Some(CodeRefusal::NotAccepted)));
    let task = flow.submit_code("ABCD2346");
    assert!(matches!(task, Some(FlowTask::JoinQueue { .. })));
}

#[test]
fn a_code_another_join_uses_is_told_in_the_code_view() {
    let mut flow = at_code_view();
    flow.submit_code("ABCD2345");
    let task =
        flow.receive_task_result(queue_joined(Err(RecoveryFailure::CodeInUse)));
    assert_eq!(task, None);
    assert_eq!(flow.view(), &code_entry_view(Some(CodeRefusal::InUse)));
}

#[test]
fn a_saved_request_whose_code_is_in_use_waits_for_the_code() {
    let mut flow = at_code_phase();
    use_recovery_service(&mut flow);
    let task = flow.receive_task_result(saved_request_resumed(Some(
        key_status(KeyProgress::WaitingForCode),
    )));
    assert_eq!(flow.view(), &View::WaitingForCode);
    assert_eq!(
        task,
        Some(FlowTask::CheckKeyRequestLater {
            request_number: 1,
            delay: INTERVAL
        })
    );

    flow.receive_task_result(key_request_status_result(
        1,
        Ok(KeyProgress::WaitingForKey(None)),
    ));
    assert_eq!(flow.view(), &View::WaitingForKey { queue: None });
}

#[test]
fn back_while_waiting_for_the_code_cancels_the_request() {
    let mut flow = at_code_phase();
    use_recovery_service(&mut flow);
    flow.receive_task_result(saved_request_resumed(Some(key_status(
        KeyProgress::WaitingForCode,
    ))));
    let task = flow.go_back_from_view();
    assert_eq!(task, Some(FlowTask::CancelKeyRequest { request_number: 1 }));
    flow.receive_task_result(key_request_cancelled(1, Ok(())));
    assert_eq!(flow.view(), &code_entry_view(None));
}

#[test]
fn a_cancel_the_service_did_not_take_is_told_and_the_request_stays() {
    let mut flow = flow_waiting_for_key();
    flow.go_back_from_view();
    let failure = RecoveryFailure::NotCancelled;
    let task = flow.receive_task_result(key_request_cancelled(2, Err(failure)));
    assert_eq!(task, None);
    assert_eq!(flow.view(), &View::Notice(Notice::RecoveryFailed(failure)));
}

#[test]
fn a_code_whose_recovery_ended_is_told_in_the_code_view() {
    let mut flow = at_code_view();
    flow.submit_code("ABCD2345");
    flow.receive_task_result(queue_joined(Err(RecoveryFailure::CodeEnded)));
    assert_eq!(flow.view(), &code_entry_view(Some(CodeRefusal::Ended)));
}

#[test]
fn back_from_the_queue_cancels_and_the_same_code_joins_again() {
    let mut flow = flow_waiting_for_key();
    let task = flow.go_back_from_view();
    assert_eq!(task, Some(FlowTask::CancelKeyRequest { request_number: 2 }));
    assert_eq!(flow.view(), &View::Requesting);
    flow.receive_task_result(key_request_cancelled(2, Ok(())));
    assert_eq!(flow.view(), &code_entry_view(None));

    flow.receive_task_result(key_request_status_result(
        2,
        Ok(KeyProgress::KeyReceived),
    ));
    assert_eq!(flow.view(), &code_entry_view(None));
    let task = flow.submit_code("abcd2345");
    assert!(matches!(
        task,
        Some(FlowTask::JoinQueue { request_number: 3, .. })
    ));
}

#[test]
fn a_saved_request_in_the_queue_continues_without_a_code() {
    let mut flow = at_code_phase();
    use_recovery_service(&mut flow);
    let place = QueuePlace { position: 2 };
    let task = flow.receive_task_result(saved_request_resumed(Some(
        key_status(KeyProgress::WaitingForKey(Some(place))),
    )));
    assert_eq!(flow.view(), &View::WaitingForKey { queue: Some(place) });
    assert_eq!(
        task,
        Some(FlowTask::CheckKeyRequestLater {
            request_number: 1,
            delay: INTERVAL
        })
    );

    flow.go_back_from_view();
    flow.receive_task_result(key_request_cancelled(1, Ok(())));
    assert_eq!(flow.view(), &code_entry_view(None));
}

#[test]
fn the_received_key_finishes_the_code_phase() {
    let mut flow = flow_waiting_for_key();
    assert_eq!(
        flow.receive_task_result(key_request_status_result(
            2,
            Ok(KeyProgress::KeyReceived)
        )),
        None
    );
    assert_phase(&flow, Problem::ForgottenPin, 2);
}

#[test]
fn a_queued_request_shows_its_place_and_checks_at_the_given_pace() {
    let mut flow = flow_waiting_for_key();
    let place = QueuePlace { position: 3 };
    let slower = Duration::from_secs(60);
    let task = flow.receive_task_result(TaskResult::KeyRequestChecked {
        request_number: 2,
        result: Ok(KeyStatus {
            progress: KeyProgress::WaitingForKey(Some(place)),
            check_interval: slower,
        }),
    });
    assert_eq!(flow.view(), &View::WaitingForKey { queue: Some(place) });
    assert_eq!(
        task,
        Some(FlowTask::CheckKeyRequestLater {
            request_number: 2,
            delay: slower
        })
    );
}

#[test]
fn a_request_that_failed_on_the_device_stays_for_the_next_try() {
    let mut flow = flow_waiting_for_key();
    let task = flow.receive_task_result(key_request_status_result(
        2,
        Err(RecoveryFailure::Failed),
    ));
    assert_eq!(task, None);
}

#[test]
fn a_request_the_service_ended_or_failed_is_told_and_left_to_it() {
    for failure in [RecoveryFailure::Ended, RecoveryFailure::KeyServiceFailed] {
        let mut flow = flow_waiting_for_key();
        let task = flow
            .receive_task_result(key_request_status_result(2, Err(failure)));
        assert_eq!(task, None);
        assert_eq!(flow.view(), &View::Notice(Notice::RecoveryFailed(failure)));
    }
}

#[test]
fn an_unreachable_service_is_checked_again_a_few_times() {
    let mut flow = flow_waiting_for_key();
    for _ in 0..UNREACHABLE_CHECKS {
        let task = flow.receive_task_result(key_request_status_result(
            2,
            Err(RecoveryFailure::Unreachable),
        ));
        assert!(matches!(task, Some(FlowTask::CheckKeyRequestLater { .. })));
    }
    let task = flow.receive_task_result(key_request_status_result(
        2,
        Err(RecoveryFailure::Unreachable),
    ));
    assert_eq!(task, None);
    assert_eq!(
        flow.view(),
        &View::Notice(Notice::RecoveryFailed(RecoveryFailure::Unreachable))
    );
}

#[test]
fn a_check_of_an_earlier_request_is_dropped() {
    let mut flow = flow_waiting_for_key();
    flow.go_back_from_view();
    flow.receive_task_result(key_request_cancelled(2, Ok(())));
    flow.submit_code("ABCD2345");
    flow.receive_task_result(TaskResult::QueueJoined {
        request_number: 3,
        result: Ok(key_status(KeyProgress::WaitingForKey(None))),
    });
    flow.receive_task_result(key_request_status_result(
        2,
        Ok(KeyProgress::KeyReceived),
    ));
    assert_eq!(flow.view(), &View::WaitingForKey { queue: None });
}

#[test]
fn a_saved_request_continues_after_the_network() {
    let mut flow = Flow::new();
    let first_task = flow.start();
    assert_eq!(first_task, FlowTask::FindDevicePartitions);
    flow.receive_task_result(TaskResult::DevicePartitionsFound {
        partitions: vec![partition("vda1", SERIAL_NUMBER)],
    });
    flow.receive_task_result(TaskResult::DevicePartitionRead {
        problem: Some(Problem::ForgottenPin),
        locale: None,
        address: Some(ADDRESS.to_string()),
    });
    assert_phase(&flow, Problem::ForgottenPin, 0);
    flow.proceed_from_view();
    flow.receive_task_result(TaskResult::NetworkConnectionChecked {
        connected: true,
    });
    let task = use_recovery_service(&mut flow);
    assert_eq!(
        task,
        Some(FlowTask::ResumeSavedRequest {
            request_number: 1,
            problem: Problem::ForgottenPin,
            address: ADDRESS.to_string(),
        })
    );
}

#[test]
fn a_join_without_an_answer_leaves_the_code_view_open() {
    let mut flow = at_code_view();
    flow.submit_code("ABCD2345");
    let task = flow
        .receive_task_result(queue_joined(Err(RecoveryFailure::Unreachable)));
    assert_eq!(task, None);
    let refusal = CodeRefusal::Failed(RecoveryFailure::Unreachable);
    assert_eq!(flow.view(), &code_entry_view(Some(refusal)));
    let another_code_task = flow.submit_code("BCDE2345");
    assert!(another_code_task.is_some());
}

#[test]
fn a_saved_request_without_an_answer_leaves_the_code_view_open() {
    let mut flow = at_code_phase();
    use_recovery_service(&mut flow);
    flow.receive_task_result(TaskResult::SavedRequestResumed {
        request_number: 1,
        result: Err(RecoveryFailure::Unreachable),
    });
    let refusal = CodeRefusal::Failed(RecoveryFailure::Unreachable);
    assert_eq!(flow.view(), &code_entry_view(Some(refusal)));
}

#[test]
fn a_device_without_its_bundle_is_told_instead_of_the_code_view() {
    let mut flow = at_code_phase();
    use_recovery_service(&mut flow);
    flow.receive_task_result(TaskResult::SavedRequestResumed {
        request_number: 1,
        result: Err(RecoveryFailure::NoBundle),
    });
    assert_eq!(
        flow.view(),
        &View::Notice(Notice::RecoveryFailed(RecoveryFailure::NoBundle))
    );
}
