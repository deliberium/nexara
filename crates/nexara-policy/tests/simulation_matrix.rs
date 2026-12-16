use nexara_core::{
    ActionClass, CapabilitySensitivity, ToolCapability, ToolDescriptor, ToolRegistry, TrustTier,
};
use nexara_policy::{PolicyCompileOptions, PolicyCompiler, SimulationDecision, simulate_catalog};

fn tool(name: &str, capability: ToolCapability) -> ToolDescriptor {
    ToolDescriptor {
        name: name.to_string(),
        description: name.to_string(),
        tags: Vec::new(),
        scopes: vec!["read".to_string()],
        trust_tier: TrustTier::RemoteNexara,
        action_class: capability.action_class,
        enabled: true,
        input_schema: None,
        guidance: None,
        capabilities: vec![capability],
        effects: Vec::new(),
    }
}

fn capability(id: &str, path: &[&str], op: &str, action: ActionClass) -> ToolCapability {
    ToolCapability {
        id: id.to_string(),
        display_name: Some(id.to_string()),
        description: Some(format!("Capability {id}")),
        resource: path[0].to_string(),
        resource_path: path.iter().map(|part| (*part).to_string()).collect(),
        operation: op.to_string(),
        action_class: action,
        sensitivity: CapabilitySensitivity::Business,
        aliases: Vec::new(),
    }
}

#[test]
fn simulates_policy_against_shop_catalog() {
    let compiled = PolicyCompiler::default()
        .compile(
            "reads orders, never refunds",
            PolicyCompileOptions::default(),
        )
        .unwrap();
    let mut registry = ToolRegistry::new();
    registry.register(tool(
        "shopify.get_order",
        capability("orders.read", &["orders"], "read", ActionClass::Read),
    ));
    registry.register(tool(
        "shopify.create_refund",
        capability(
            "orders.refunds.create",
            &["orders", "refunds"],
            "create",
            ActionClass::Write,
        ),
    ));
    registry.register(ToolDescriptor::read_only(
        "shopify.legacy_lookup",
        "Legacy lookup without semantic metadata",
    ));

    let simulation = simulate_catalog(&compiled.policy, &registry);
    let decision = |name: &str| {
        simulation
            .tools
            .iter()
            .find(|tool| tool.tool == name)
            .unwrap()
            .decision
    };

    assert_eq!(decision("shopify.get_order"), SimulationDecision::Allow);
    assert_eq!(decision("shopify.create_refund"), SimulationDecision::Deny);
    assert_eq!(
        decision("shopify.legacy_lookup"),
        SimulationDecision::MissingCapability
    );
}

#[test]
fn negated_read_only_never_grants_access() {
    for intent in [
        "deny read-only orders",
        "never read only orders",
        "cannot read-only orders",
        "do not read-only orders",
    ] {
        let contract = PolicyCompiler::default()
            .compile(intent, Default::default())
            .unwrap()
            .policy;
        let order = tool(
            "lookup",
            capability("orders.read", &["orders"], "read", ActionClass::Read),
        );
        assert_eq!(
            contract.evaluate_tool(&order, true).decision,
            nexara_core::PolicyEvaluationDecision::Denied,
            "{intent}"
        );
    }
}

#[test]
fn every_read_clause_requires_export_confirmation_without_granting_export() {
    use nexara_core::PolicyEvaluationDecision::*;
    let contract = PolicyCompiler::default()
        .compile("read orders, read customers", Default::default())
        .unwrap()
        .policy;
    for resource in ["orders", "customers"] {
        let export = tool(
            "export",
            capability(
                &format!("{resource}.export"),
                &[resource],
                "export",
                ActionClass::Read,
            ),
        );
        assert_eq!(
            contract.evaluate_tool(&export, false).decision,
            ConfirmationRequired
        );
        assert_eq!(
            contract.evaluate_tool(&export, true).decision,
            NoMatchingAllow
        );
    }
}

#[test]
fn catalog_simulation_denies_missing_request_facts() {
    let mut contract = PolicyCompiler::default()
        .compile("read orders", Default::default())
        .unwrap()
        .policy;
    contract.rules[0].condition = Some(
        serde_json::from_value(serde_json::json!({"allowed_hosts":["orders.example"]})).unwrap(),
    );
    let mut registry = ToolRegistry::new();
    registry.register(tool(
        "lookup",
        capability("orders.read", &["orders"], "read", ActionClass::Read),
    ));
    assert_eq!(
        simulate_catalog(&contract, &registry).tools[0].decision,
        SimulationDecision::Deny
    );
}
