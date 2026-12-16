use async_trait::async_trait;
use axum::http::{HeaderMap, header};
use nexara_core::{
    ActionClass, EffectiveTrustPolicy, ToolCallRequest, ToolCallResult, ToolDescriptor,
    TrustProfile,
};
use nexara_registry::JsonFileInstalledSkillStore;
use nexara_runtime::{
    HostToolExecutor, NexaraRuntime, NexaraRuntimeConfig, StaticToolCatalog, TrustPolicyResolver,
};
use nexara_server::{
    IdentityProvider, NexaraServerState, ServerAuth, ServerMetrics, memory_secret_store,
    router_with_identity,
};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy)]
enum User {
    Reader,
    Editor,
}

struct DemoUsers;

#[async_trait]
impl IdentityProvider<User> for DemoUsers {
    async fn authenticate(&self, headers: &HeaderMap) -> Option<User> {
        // Loopback demo only. Replace this lookup with your session verifier.
        match headers.get(header::AUTHORIZATION)?.to_str().ok()? {
            "Bearer dev-token" => Some(User::Reader),
            "Bearer dev-editor" => Some(User::Editor),
            _ => None,
        }
    }

    fn granted_scopes(&self, user: &User) -> Vec<String> {
        match user {
            User::Reader => vec!["read".into()],
            User::Editor => vec!["read".into(), "write".into()],
        }
    }
}

impl TrustPolicyResolver<User> for DemoUsers {
    fn resolve(&self, user: &User) -> EffectiveTrustPolicy {
        let mut policy = EffectiveTrustPolicy::for_profile(TrustProfile::Observe);
        if matches!(user, User::Editor) {
            policy.allow_write = true;
            policy.require_confirmation_for_write = false;
        }
        policy
    }

    fn audit_caller<'a>(&self, user: &'a User) -> &'a str {
        match user {
            User::Reader => "demo-1",
            User::Editor => "demo-2",
        }
    }
}

#[derive(Default)]
struct Counter(AtomicU64);

#[async_trait]
impl HostToolExecutor<User> for Counter {
    async fn call_host_tool(
        &self,
        tool: &ToolDescriptor,
        _request: ToolCallRequest,
        _user: User,
    ) -> Result<ToolCallResult, nexara_core::NexaraError> {
        let count = match tool.name.as_str() {
            "status" => self.0.load(Ordering::Relaxed),
            "increment" => self.0.fetch_add(1, Ordering::Relaxed).wrapping_add(1),
            _ => return Err(nexara_core::NexaraError::ToolNotFound),
        };
        Ok(ToolCallResult::new(
            json!({"status": "ok", "source": "local-http-server-example", "count": count}),
        ))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut increment = ToolDescriptor::read_only("increment", "Increment the local counter");
    increment.action_class = ActionClass::Write;
    increment.scopes = vec!["write".into()];
    let runtime = Arc::new(NexaraRuntime::new(
        NexaraRuntimeConfig::default(),
        Arc::new(StaticToolCatalog::new(vec![
            ToolDescriptor::read_only("status", "Read the local counter"),
            increment,
        ])),
        Arc::new(Counter::default()),
        Arc::new(DemoUsers),
    ));
    let tempdir = tempfile::tempdir()?;
    let state = NexaraServerState {
        runtime,
        auth: ServerAuth::default(), // No admin credentials in this demo.
        installed_skills: JsonFileInstalledSkillStore::new(tempdir.path().join("skills.json")),
        secrets: memory_secret_store(),
        metrics: Arc::new(ServerMetrics::default()),
    };
    let app = router_with_identity(state, Arc::new(DemoUsers));
    let addr = SocketAddr::from(([127, 0, 0, 1], 3977));
    println!("Compare the reader and editor tool lists");
    for token in ["dev-token", "dev-editor"] {
        println!("curl -H 'Authorization: Bearer {token}' http://{addr}/v1/nexara/tools");
    }
    axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;
    Ok(())
}
