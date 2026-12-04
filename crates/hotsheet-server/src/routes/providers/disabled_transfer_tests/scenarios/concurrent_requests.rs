use super::*;

fn post(
    state: &AppState,
    route: &str,
    payload: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(request(state, route, payload))
}

pub(super) async fn hs2_a9yr51_hosted_copy_waits_for_move_retirement(
    state: &AppState,
    config: &ProviderConfigRegistry,
    source: &Counted,
    destination: &FsStore,
) {
    records(config, vec![]);
    let moving = seed(state, "Synthetic source for a concurrent retry").await;
    let unrelated = seed(state, "Synthetic source for an independent operation").await;
    let before = destination.list_tickets().unwrap().len();
    let transfer =
        |native, operation| body("external-source", native, "external-destination", operation);
    let (close_entered, closing) = mpsc::channel();
    let (finish_close, close_released) = mpsc::channel();
    *source.close_rendezvous.lock().unwrap() = Some(Rendezvous {
        ready: close_entered,
        release: close_released,
    });

    std::thread::scope(|scope| {
        let moving_payload = transfer(moving.as_str(), "shared-operation");
        let move_request = scope.spawn(|| post(state, "/provider-transfers/move", moving_payload));
        closing.recv_timeout(Duration::from_secs(5)).unwrap();

        let (retry_started, trying) = mpsc::channel();
        let (copy_complete, copied) = mpsc::channel();
        let duplicate = transfer(moving.as_str(), "shared-operation");
        scope.spawn(move || {
            retry_started.send(()).unwrap();
            copy_complete
                .send(post(state, "/provider-transfers/copy", duplicate))
                .unwrap();
        });
        trying.recv_timeout(Duration::from_secs(5)).unwrap();

        let independent = transfer(unrelated.as_str(), "independent-operation");
        let (other_status, other_result) = scope
            .spawn(|| post(state, "/provider-transfers/copy", independent))
            .join()
            .unwrap();
        assert_eq!(other_status, StatusCode::CREATED, "{other_result}");

        let earlier = copied.recv_timeout(Duration::from_secs(1));
        records(
            config,
            vec![connection(
                "external-source",
                "gitlab",
                true,
                MISSING_ACCOUNT,
            )],
        );
        finish_close.send(()).unwrap();
        assert!(
            matches!(earlier, Err(mpsc::RecvTimeoutError::Timeout)),
            "the copy finished while the same operation was retiring its source: {earlier:?}"
        );
        let (move_status, move_result) = move_request.join().unwrap();
        let (retry_status, retry_result) = copied.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(move_status, StatusCode::OK, "{move_result}");
        disabled(retry_status, &retry_result, "external-source");
        assert_eq!(move_result["moved"], true);

        records(config, vec![]);
        let replay = transfer(moving.as_str(), "shared-operation");
        let (copy_status, copy_result) = scope
            .spawn(|| post(state, "/provider-transfers/copy", replay))
            .join()
            .unwrap();
        assert_eq!(copy_status, StatusCode::CREATED, "{copy_result}");
        assert_eq!(copy_result["moved"], false);
        assert_eq!(move_result["destination"], copy_result["destination"]);
        assert_ne!(move_result["destination"], other_result["destination"]);
    });

    assert_eq!(destination.list_tickets().unwrap().len(), before + 2);
    assert_eq!(
        source.inner.get(&moving).unwrap().close_reason,
        Some(CloseReason::Obsolete)
    );
}
