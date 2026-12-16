use nexara_core::{
    ActionClass, ToolBroker, ToolDescriptor, ToolRegistry, ToolSelectionRequest, TrustTier,
};

fn descriptor(name: &str, tags: &[&str]) -> ToolDescriptor {
    ToolDescriptor {
        name: name.to_string(),
        description: "test tool".to_string(),
        tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
        scopes: vec!["read".to_string()],
        trust_tier: TrustTier::Builtin,
        action_class: ActionClass::Read,
        enabled: true,
        input_schema: None,
        guidance: None,
        capabilities: Vec::new(),
        effects: Vec::new(),
    }
}

#[test]
fn broker_prefers_matching_tags() {
    let mut registry = ToolRegistry::new();
    registry.register(descriptor("memory_recall", &["memory", "recall"]));
    registry.register(descriptor("get_voice_status", &["voice", "status"]));
    let broker = ToolBroker::new();

    let selected = broker.select(
        &registry,
        &ToolSelectionRequest {
            prompt: "check voice status".to_string(),
            scopes: vec!["read".to_string()],
            max_tools: 1,
        },
    );

    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].name, "get_voice_status");
}

#[test]
fn broker_filters_by_scope() {
    let mut registry = ToolRegistry::new();
    let mut tool = descriptor("memory_recall", &["memory"]);
    tool.scopes = vec!["write".to_string()];
    registry.register(tool);
    let broker = ToolBroker::new();

    let selected = broker.select(
        &registry,
        &ToolSelectionRequest {
            prompt: "memory".to_string(),
            scopes: vec!["read".to_string()],
            max_tools: 4,
        },
    );

    assert!(selected.is_empty());
}

#[test]
fn broker_can_select_remote_read_tools() {
    let mut registry = ToolRegistry::new();
    registry.register(descriptor("get_voice_status", &["voice", "status"]));
    let mut remote = descriptor("remote_search", &["web", "search"]);
    remote.trust_tier = TrustTier::RemoteMcp;
    registry.register(remote);
    let broker = ToolBroker::new();

    let selected = broker.select(
        &registry,
        &ToolSelectionRequest {
            prompt: "search the web for release notes".to_string(),
            scopes: vec!["read".to_string()],
            max_tools: 1,
        },
    );

    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].name, "remote_search");
    assert_eq!(selected[0].trust_tier, TrustTier::RemoteMcp);
}

#[test]
fn one_learning_batch_only_sees_eligible_tools_and_remains_bounded() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Batch(Arc<AtomicUsize>);
    impl nexara_core::ToolUsageSignalProvider for Batch {
        fn score_adjustment(&self, _: &ToolDescriptor, _: &ToolSelectionRequest) -> f32 {
            panic!("unexpected individual lookup")
        }
        fn score_adjustments(
            &self,
            tools: &[ToolDescriptor],
            _: &ToolSelectionRequest,
        ) -> Vec<f32> {
            self.0.fetch_add(1, Ordering::Relaxed);
            assert_eq!(tools.len(), 2);
            assert_eq!(tools[0].name, "a");
            assert_eq!(tools[1].name, "b");
            vec![f32::NAN, 100.0]
        }
    }
    let mut registry = ToolRegistry::new();
    registry.register(descriptor("a", &[]));
    registry.register(descriptor("b", &[]));
    let mut hidden = descriptor("private", &[]);
    hidden.scopes = vec!["private".into()];
    registry.register(hidden);
    let count = Arc::new(AtomicUsize::new(0));
    let (tools, _) = ToolBroker::new()
        .with_usage_signals(Box::new(Batch(count.clone())), 1.0)
        .select_with_explanation(
            &registry,
            &ToolSelectionRequest {
                prompt: String::new(),
                scopes: vec!["read".into()],
                max_tools: 2,
            },
        );
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(tools[0].descriptor.name, "b");
    assert_eq!(tools[0].learned_adjustment, 1.0);
    assert_eq!(tools[1].learned_adjustment, 0.0);
}
