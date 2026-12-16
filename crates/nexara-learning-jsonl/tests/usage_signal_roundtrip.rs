use nexara_learning::{
    ToolSelectionContext, ToolUsageEvent, ToolUsageEventKind, ToolUsageSignalStore,
};
use nexara_learning_jsonl::JsonlUsageSignalStore;

#[test]
fn jsonl_store_roundtrips_and_ignores_malformed_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signals.jsonl");
    std::fs::write(&path, "{bad json}\n").unwrap();
    let store = JsonlUsageSignalStore::new(&path);
    store
        .record(ToolUsageEvent {
            tool_name: "search".to_string(),
            context: ToolSelectionContext::default(),
            kind: ToolUsageEventKind::Success,
            timestamp_unix_ms: 1,
            latency_ms: None,
        })
        .unwrap();

    assert_eq!(store.events_for_tool("search").unwrap().len(), 1);
}

#[test]
fn batch_matches_full_history_as_log_grows_with_out_of_order_events() {
    use nexara_learning::{DecayConfig, LearningScorer};
    let dir = tempfile::tempdir().unwrap();
    let store = JsonlUsageSignalStore::new(dir.path().join("log"));
    let scorer = LearningScorer::new(100.0).with_decay(DecayConfig {
        half_life_ms: Some(100),
    });
    let names = ["second", "absent", "first"];
    for batch in 0..3 {
        for i in 0..100 {
            for name in ["first", "second", "other"] {
                store
                    .record(ToolUsageEvent {
                        tool_name: name.to_owned(),
                        context: Default::default(),
                        kind: if name == "first" {
                            ToolUsageEventKind::Success
                        } else {
                            ToolUsageEventKind::Failure
                        },
                        timestamp_unix_ms: if i == 0 { 500 } else { batch * 100 + i },
                        latency_ms: None,
                    })
                    .unwrap();
            }
        }
        let scores = store.score_tools(&names, &scorer).unwrap();
        for (name, score) in names.iter().zip(&scores) {
            let all = store.events_for_tool(name).unwrap();
            assert_eq!(*score, scorer.score_events(&all));
        }
        assert!(scores[0] < 0.0 && scores[1] == 0.0 && scores[2] > 0.0);
    }
}
