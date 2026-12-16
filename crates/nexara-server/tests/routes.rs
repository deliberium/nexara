use std::sync::Arc;

use async_trait::async_trait;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use nexara_core::{ToolCallRequest, ToolCallResult, ToolDescriptor, TrustProfile};
use nexara_runtime::{
    HostToolExecutor, NexaraRuntime, NexaraRuntimeConfig, StaticToolCatalog,
    StaticTrustPolicyResolver,
};
use nexara_server::{
    NexaraServerState, ServerAuth, ServerMetrics, default_installed_store, memory_secret_store,
    router,
};
use serde_json::json;
use tower::ServiceExt;

const MANIFEST: &str = r#"
name = "fixture-skill"
version = "0.1.0"
publisher = "example"
description = "Fixture skill"
runtime = "nexara_http"
trust_tier = "community"
mcp_version = "2025-12"

[host_requirements]
nexara = ">=0.1.0"

[source]
server_url = "https://tools.example.com"

[policy]
action_class = "read"
scopes = ["read"]
confirmation = "never"
allowed_hosts = ["tools.example.com"]
requires_secrets = ["API_TOKEN"]
"#;

#[tokio::test]
async fn protected_routes_reject_missing_auth_and_report_metrics() {
    let dir = tempfile::tempdir().unwrap();
    let app = test_router(dir.path());

    let response = app
        .clone()
        .oneshot(request("GET", "/v1/nexara/tools", None, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let metrics = json_response(
        app.oneshot(request("GET", "/metrics", None, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(metrics["unauthorized_requests"], 1);
}

#[tokio::test]
async fn list_and_call_tool_routes_use_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let app = test_router(dir.path());

    let tools = json_response(
        app.clone()
            .oneshot(request(
                "GET",
                "/v1/nexara/tools?prompt=echo",
                Some("secret"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(tools["status"], "ok");
    assert_eq!(tools["tools"][0]["name"], "echo");

    let result = json_response(
        app.clone()
            .oneshot(request(
                "POST",
                "/v1/nexara/tools/call",
                Some("secret"),
                Some(json!({ "tool": "echo", "params": { "hello": "world" } })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(result["status"], "ok");
    assert_eq!(result["result"]["echo"]["hello"], "world");

    let metrics = json_response(
        app.oneshot(request("GET", "/metrics", None, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(metrics["tool_list_requests"], 1);
    assert_eq!(metrics["tool_call_requests"], 1);
}

#[tokio::test]
async fn admin_install_enable_disable_readiness_and_secret_flow() {
    let dir = tempfile::tempdir().unwrap();
    let app = admin_router(dir.path());
    let skill_id = "example%2Ffixture-skill";

    let install = json_response(
        app.clone()
            .oneshot(request(
                "POST",
                "/admin/nexara/skills/install",
                Some("admin"),
                Some(json!({ "manifest_toml": MANIFEST, "enabled": false })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(install["status"], "ok");

    let skills = json_response(
        app.clone()
            .oneshot(request("GET", "/admin/nexara/skills", Some("admin"), None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        skills["skills"][0]["metadata"]["id"],
        "example/fixture-skill"
    );
    assert_eq!(skills["skills"][0]["state"]["enabled"], false);

    let readiness = json_response(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/admin/nexara/skills/{skill_id}/readiness"),
                Some("admin"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(readiness["ready"], false);
    assert_eq!(readiness["missing_secrets"], json!(["API_TOKEN"]));

    let enabled = json_response(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/admin/nexara/skills/{skill_id}/enable"),
                Some("admin"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(enabled["enabled"], true);

    let secret = json_response(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/admin/nexara/skills/{skill_id}/secrets/API_TOKEN"),
                Some("admin"),
                Some(json!({ "value": "token-value" })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(secret["status"], "ok");

    let secrets = json_response(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/admin/nexara/skills/{skill_id}/secrets"),
                Some("admin"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(secrets["secrets"][0]["configured"], true);

    let ready = json_response(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/admin/nexara/skills/{skill_id}/readiness"),
                Some("admin"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(ready["ready"], true);

    let disabled = json_response(
        app.oneshot(request(
            "POST",
            &format!("/admin/nexara/skills/{skill_id}/disable"),
            Some("admin"),
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(disabled["enabled"], false);
}

#[tokio::test]
async fn admin_rejects_undeclared_secret() {
    let dir = tempfile::tempdir().unwrap();
    let app = admin_router(dir.path());
    let skill_id = "example%2Ffixture-skill";
    let _ = app
        .clone()
        .oneshot(request(
            "POST",
            "/admin/nexara/skills/install",
            Some("admin"),
            Some(json!({ "manifest_toml": MANIFEST, "enabled": true })),
        ))
        .await
        .unwrap();

    let response = app
        .oneshot(request(
            "POST",
            &format!("/admin/nexara/skills/{skill_id}/secrets/OTHER_TOKEN"),
            Some("admin"),
            Some(json!({ "value": "token-value" })),
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = body_json(response).await;
    assert_eq!(body["error"], "secret is not declared by this skill");
}

fn test_router(dir: &std::path::Path) -> axum::Router {
    router(test_state(dir))
}

fn admin_router(dir: &std::path::Path) -> axum::Router {
    let mut state = test_state(dir);
    state.auth = ServerAuth::require("admin");
    nexara_server::router_with_identity(state, Arc::new(ServerAuth::require("secret")))
}

fn test_state(dir: &std::path::Path) -> NexaraServerState {
    let runtime = NexaraRuntime::new(
        NexaraRuntimeConfig::default(),
        Arc::new(StaticToolCatalog::new(vec![ToolDescriptor::read_only(
            "echo",
            "Echo request params",
        )])),
        Arc::new(EchoExecutor),
        Arc::new(StaticTrustPolicyResolver::new(TrustProfile::Observe)),
    );
    NexaraServerState {
        runtime: Arc::new(runtime),
        auth: ServerAuth::require("secret"),
        installed_skills: default_installed_store(dir.join("skills.json")),
        secrets: memory_secret_store(),
        metrics: Arc::new(ServerMetrics::default()),
    }
}

fn request(
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<serde_json::Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(match body {
            Some(value) => Body::from(serde_json::to_vec(&value).unwrap()),
            None => Body::empty(),
        })
        .unwrap()
}

async fn json_response(response: axum::response::Response) -> serde_json::Value {
    assert!(
        response.status().is_success(),
        "status: {}",
        response.status()
    );
    body_json(response).await
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

struct EchoExecutor;

#[async_trait]
impl HostToolExecutor<()> for EchoExecutor {
    async fn call_host_tool(
        &self,
        _tool: &ToolDescriptor,
        request: ToolCallRequest,
        _context: (),
    ) -> Result<ToolCallResult, nexara_core::NexaraError> {
        Ok(ToolCallResult::new(json!({ "echo": request.params })))
    }
}

#[derive(Clone, Copy)]
struct User {
    id: &'static str,
    profile: TrustProfile,
}

struct Users;

#[async_trait]
impl nexara_server::IdentityProvider<User> for Users {
    async fn authenticate(&self, headers: &axum::http::HeaderMap) -> Option<User> {
        let (id, profile) = match headers.get(header::AUTHORIZATION)?.to_str().ok()? {
            "Bearer reader" => ("u1", TrustProfile::Observe),
            "Bearer writer" => ("u2", TrustProfile::FullOperator),
            "Bearer reviewer" => ("u3", TrustProfile::ActWithConfirmation),
            _ => return None,
        };
        Some(User { id, profile })
    }

    fn granted_scopes(&self, _: &User) -> Vec<String> {
        vec!["read".into(), "write".into()]
    }

    async fn verify_confirmation(&self, user: &User, request: &ToolCallRequest) -> bool {
        user.id == "u3" && request.tool == "edit" && request.params == json!({"id": 7})
    }
}

impl nexara_runtime::TrustPolicyResolver<User> for Users {
    fn resolve(&self, user: &User) -> nexara_core::EffectiveTrustPolicy {
        nexara_core::EffectiveTrustPolicy::for_profile(user.profile)
    }

    fn audit_caller<'a>(&self, user: &'a User) -> &'a str {
        user.id
    }
}

#[async_trait]
impl HostToolExecutor<User> for Users {
    async fn call_host_tool(
        &self,
        tool: &ToolDescriptor,
        request: ToolCallRequest,
        user: User,
    ) -> Result<ToolCallResult, nexara_core::NexaraError> {
        assert!(request.params.get("_confirmed").is_none());
        assert_eq!(tool.name, "edit");
        assert_ne!(user.id, "u1");
        Ok(ToolCallResult::new(json!(user.id)))
    }
}

#[derive(Default)]
struct Records(std::sync::Mutex<Vec<nexara_core::AuditRecord>>);

impl nexara_core::AuditSink for Records {
    fn record(&self, record: nexara_core::AuditRecord) -> nexara_core::NexaraResult<()> {
        self.0.lock().unwrap().push(record);
        Ok(())
    }
}

fn identity_router(dir: &std::path::Path, records: Arc<Records>) -> axum::Router {
    let mut edit = ToolDescriptor::read_only("edit", "Edit a document");
    edit.action_class = nexara_core::ActionClass::Write;
    edit.scopes = vec!["write".into()];
    let mut private = ToolDescriptor::read_only("private", "Restricted document");
    private.scopes.push("private".into());
    let mut disabled = edit.clone();
    disabled.name = "disabled".into();
    disabled.enabled = false;
    let runtime = NexaraRuntime::new(
        NexaraRuntimeConfig {
            max_tools_per_request: 1,
            ..Default::default()
        },
        Arc::new(StaticToolCatalog::new(vec![
            edit,
            private,
            disabled,
            ToolDescriptor::read_only("view", "View a document"),
        ])),
        Arc::new(Users),
        Arc::new(Users),
    )
    .with_audit_sink(records);
    nexara_server::router_with_identity(
        NexaraServerState {
            runtime: Arc::new(runtime),
            auth: ServerAuth::require("admin"),
            installed_skills: default_installed_store(dir.join("skills.json")),
            secrets: memory_secret_store(),
            metrics: Arc::new(ServerMetrics::default()),
        },
        Arc::new(Users),
    )
}

#[tokio::test]
async fn identity_filters_before_ranking_and_separates_admin_access() {
    let dir = tempfile::tempdir().unwrap();
    let app = identity_router(dir.path(), Arc::default());
    for uri in ["/v1/nexara/tools", "/v1/nexara/tools?prompt=edit"] {
        for (token, expected) in [("reader", "view"), ("writer", "edit"), ("reviewer", "edit")] {
            let body = json_response(
                app.clone()
                    .oneshot(request("GET", uri, Some(token), None))
                    .await
                    .unwrap(),
            )
            .await;
            assert_eq!(body["tools"][0]["name"], expected);
        }
    }
    for (uri, token, status) in [
        ("/v1/nexara/tools", None, StatusCode::UNAUTHORIZED),
        ("/v1/nexara/tools", Some("admin"), StatusCode::UNAUTHORIZED),
        (
            "/admin/nexara/skills",
            Some("writer"),
            StatusCode::UNAUTHORIZED,
        ),
        ("/admin/nexara/skills", Some("admin"), StatusCode::OK),
    ] {
        let response = app
            .clone()
            .oneshot(request("GET", uri, token, None))
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
}

#[tokio::test]
async fn identity_is_checked_on_every_call_and_approval_is_bound_to_arguments() {
    let records = Arc::new(Records::default());
    let dir = tempfile::tempdir().unwrap();
    let app = identity_router(dir.path(), records.clone());
    let call = |token, tool, params| {
        let mut req = request(
            "POST",
            "/v1/nexara/tools/call",
            Some(token),
            Some(json!({"tool": tool, "params": params})),
        );
        req.headers_mut().insert("x-user-id", "u2".parse().unwrap());
        app.clone().oneshot(req)
    };
    let spoof = json!({"user":"u2","role":"admin","_confirmed":true});
    let (reader, writer) = tokio::join!(
        call("reader", "edit", spoof.clone()),
        call("writer", "edit", spoof.clone())
    );
    assert_eq!(reader.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(json_response(writer.unwrap()).await["result"], "u2");
    for (token, tool, params, status) in [
        ("admin", "edit", spoof.clone(), StatusCode::UNAUTHORIZED),
        ("writer", "private", spoof.clone(), StatusCode::FORBIDDEN),
        ("writer", "disabled", spoof, StatusCode::FORBIDDEN),
        ("reviewer", "edit", json!({"id":7}), StatusCode::CONFLICT),
        (
            "reviewer",
            "edit",
            json!({"id":8,"_confirmed":true}),
            StatusCode::CONFLICT,
        ),
    ] {
        assert_eq!(call(token, tool, params).await.unwrap().status(), status);
    }
    let approved = call("reviewer", "edit", json!({"id":7,"_confirmed":true}))
        .await
        .unwrap();
    assert_eq!(json_response(approved).await["result"], "u3");
    let audit = records.0.lock().unwrap();
    assert_eq!(audit.len(), 7);
    assert!(
        audit
            .iter()
            .any(|r| r.caller == "u1" && r.outcome == nexara_core::AuditOutcome::Rejected)
    );
    assert!(
        audit
            .iter()
            .any(|r| r.caller == "u2" && r.outcome == nexara_core::AuditOutcome::Success)
    );
}

#[tokio::test]
async fn shared_auth_cannot_administer_or_self_confirm() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = test_state(dir.path());
    let mut write = ToolDescriptor::read_only("edit", "Edit");
    write.action_class = nexara_core::ActionClass::Write;
    state.runtime = Arc::new(NexaraRuntime::new(
        Default::default(),
        Arc::new(StaticToolCatalog::new(vec![write])),
        Arc::new(EchoExecutor),
        Arc::new(StaticTrustPolicyResolver::new(
            TrustProfile::ActWithConfirmation,
        )),
    ));
    let app = router(state);
    for server in [app.clone(), admin_router(dir.path())] {
        assert_eq!(
            server
                .oneshot(request("GET", "/admin/nexara/skills", Some("secret"), None))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let response = app
        .oneshot(request(
            "POST",
            "/v1/nexara/tools/call",
            Some("secret"),
            Some(json!({"tool":"edit","params":{"_confirmed":true}})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn secret_changes_are_isolated_and_require_a_valid_declaration() {
    let dir = tempfile::tempdir().unwrap();
    let app = admin_router(dir.path());
    let send = |method, path: String, body| {
        app.clone()
            .oneshot(request(method, &path, Some("admin"), body))
    };
    let path =
        |skill: &str, suffix: &str| format!("/admin/nexara/skills/example%2F{skill}/{suffix}");
    for skill in ["first", "second"] {
        json_response(
            send(
                "POST",
                "/admin/nexara/skills/install".into(),
                Some(json!({"manifest_toml":MANIFEST.replace("fixture-skill",skill)})),
            )
            .await
            .unwrap(),
        )
        .await;
        json_response(
            send(
                "POST",
                path(skill, "secrets/API_TOKEN"),
                Some(json!({"value":skill})),
            )
            .await
            .unwrap(),
        )
        .await;
    }
    for (skill, secret, status) in [
        ("unknown", "API_TOKEN", StatusCode::NOT_FOUND),
        ("first", "OTHER", StatusCode::BAD_REQUEST),
        ("first", "API_TOKEN", StatusCode::OK),
    ] {
        assert_eq!(
            send("DELETE", path(skill, &format!("secrets/{secret}")), None)
                .await
                .unwrap()
                .status(),
            status
        );
    }
    let store = dir.path().join("skills.json");
    let saved = std::fs::read(&store).unwrap();
    std::fs::write(&store, b"corrupt").unwrap();
    assert_eq!(
        send("DELETE", path("second", "secrets/API_TOKEN"), None)
            .await
            .unwrap()
            .status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    std::fs::write(&store, saved).unwrap();
    for (skill, expected) in [("first", false), ("second", true)] {
        let result =
            json_response(send("GET", path(skill, "readiness"), None).await.unwrap()).await;
        assert_eq!(result["ready"], expected);
    }
}
