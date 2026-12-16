use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get, routing::post};
use nexara_core::{ToolCallRequest, ToolCallResult};
use nexara_registry::installed::InstalledSkillStore;
use nexara_registry::{
    InstalledSkillRecord, InstalledSkillState, JsonFileInstalledSkillStore,
    parse_skill_manifest_str,
};
use nexara_runtime::NexaraRuntime;
use nexara_secrets::{MemorySecretStore, SecretStore, SecretValue};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use subtle::ConstantTimeEq;

#[derive(Clone)]
pub struct NexaraServerState<C = ()> {
    pub runtime: Arc<NexaraRuntime<C>>,
    /// Tool credentials for router, admin credentials for router_with_identity.
    pub auth: ServerAuth,
    pub installed_skills: JsonFileInstalledSkillStore,
    pub secrets: Arc<dyn SecretStore>,
    pub metrics: Arc<ServerMetrics>,
}

#[derive(Debug, Default)]
pub struct ServerMetrics {
    pub tool_list_requests: AtomicU64,
    pub tool_call_requests: AtomicU64,
    pub admin_requests: AtomicU64,
    pub unauthorized_requests: AtomicU64,
}

#[derive(Clone, Default)]
pub struct ServerAuth {
    pub bearer_token: Option<String>,
    pub allow_dev_no_auth: bool,
    pub authorizer: Option<Arc<dyn Authorizer>>,
}

impl std::fmt::Debug for ServerAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerAuth")
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| "[redacted]"),
            )
            .field("allow_dev_no_auth", &self.allow_dev_no_auth)
            .field("authorizer", &self.authorizer.as_ref().map(|_| "custom"))
            .finish()
    }
}

pub trait Authorizer: Send + Sync {
    fn authorize(&self, headers: &HeaderMap) -> bool;
}

impl ServerAuth {
    pub fn require(token: impl Into<String>) -> Self {
        Self {
            bearer_token: Some(token.into()),
            allow_dev_no_auth: false,
            authorizer: None,
        }
    }

    pub fn with_authorizer(authorizer: Arc<dyn Authorizer>) -> Self {
        Self {
            bearer_token: None,
            allow_dev_no_auth: false,
            authorizer: Some(authorizer),
        }
    }

    pub fn authorize(&self, headers: &HeaderMap) -> bool {
        if let Some(authorizer) = &self.authorizer {
            return authorizer.authorize(headers);
        }
        if self.allow_dev_no_auth {
            return true;
        }
        let Some(expected) = &self.bearer_token else {
            return false;
        };
        let Some(raw) = headers.get(axum::http::header::AUTHORIZATION) else {
            return false;
        };
        let Ok(raw) = raw.to_str() else {
            return false;
        };
        let Some(actual) = raw.strip_prefix("Bearer ") else {
            return false;
        };
        if expected.trim().is_empty()
            || headers
                .get_all(axum::http::header::AUTHORIZATION)
                .iter()
                .count()
                != 1
        {
            return false;
        }
        actual.as_bytes().ct_eq(expected.as_bytes()).into()
    }
}

/// Authenticate each request using trusted credentials. Return only verified
/// context, never raw credentials. Return None on authentication failure.
#[async_trait::async_trait]
pub trait IdentityProvider<C: Sync>: Send + Sync {
    async fn authenticate(&self, headers: &HeaderMap) -> Option<C>;

    /// No scopes are granted by default. Tools require every declared scope.
    fn granted_scopes(&self, _context: &C) -> Vec<String> {
        Vec::new()
    }

    /// Verify independent approval bound to this user, tool and exact arguments.
    /// Called only when the client requests confirmation. Defaults to no approval.
    async fn verify_confirmation(&self, _context: &C, _request: &ToolCallRequest) -> bool {
        false
    }
}

#[async_trait::async_trait]
impl IdentityProvider<()> for ServerAuth {
    async fn authenticate(&self, headers: &HeaderMap) -> Option<()> {
        self.authorize(headers).then_some(())
    }

    fn granted_scopes(&self, _: &()) -> Vec<String> {
        vec!["read".into()]
    }
}

struct ToolState<C> {
    runtime: Arc<NexaraRuntime<C>>,
    provider: Arc<dyn IdentityProvider<C>>,
    metrics: Arc<ServerMetrics>,
}

struct AdminState {
    auth: ServerAuth,
    installed_skills: JsonFileInstalledSkillStore,
    secrets: Arc<dyn SecretStore>,
    metrics: Arc<ServerMetrics>,
}

/// Shared tool credentials grant the read scope and no admin access.
/// Use router_with_identity for separate admin credentials or per-user access.
pub fn router(mut state: NexaraServerState) -> Router {
    let provider = Arc::new(std::mem::take(&mut state.auth));
    router_with_identity(state, provider)
}

/// Tool routes require the identity provider on every request. Admin routes
/// use only state.auth. Neither mechanism falls back to the other.
pub fn router_with_identity<C: Clone + Send + Sync + 'static>(
    state: NexaraServerState<C>,
    provider: Arc<dyn IdentityProvider<C>>,
) -> Router {
    let tools = ToolState {
        runtime: state.runtime,
        provider,
        metrics: state.metrics.clone(),
    };
    let admin = AdminState {
        auth: state.auth,
        installed_skills: state.installed_skills,
        secrets: state.secrets,
        metrics: state.metrics,
    };
    Router::new()
        .route("/v1/nexara/tools", get(list_tools::<C>))
        .route("/v1/nexara/tools/call", post(call_tool::<C>))
        .with_state(Arc::new(tools))
        .route("/health", get(health))
        .route("/admin/nexara/skills", get(admin_list_skills))
        .route("/admin/nexara/skills/install", post(admin_install_skill))
        .route(
            "/admin/nexara/skills/{skill_id}/enable",
            post(admin_enable_skill),
        )
        .route(
            "/admin/nexara/skills/{skill_id}/disable",
            post(admin_disable_skill),
        )
        .route(
            "/admin/nexara/skills/{skill_id}/readiness",
            get(admin_skill_readiness),
        )
        .route(
            "/admin/nexara/skills/{skill_id}/secrets",
            get(admin_skill_secrets),
        )
        .route(
            "/admin/nexara/skills/{skill_id}/secrets/{secret_name}",
            post(admin_put_skill_secret).delete(admin_delete_skill_secret),
        )
        .route("/metrics", get(metrics))
        .with_state(Arc::new(admin))
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

#[derive(Debug, Deserialize, Default)]
struct ToolsQuery {
    prompt: Option<String>,
}

async fn list_tools<C: Clone + Send + Sync + 'static>(
    State(state): State<Arc<ToolState<C>>>,
    headers: HeaderMap,
    Query(query): Query<ToolsQuery>,
) -> Response {
    let Some(context) = state.provider.authenticate(&headers).await else {
        return unauthorized(&state.metrics);
    };
    state
        .metrics
        .tool_list_requests
        .fetch_add(1, Ordering::Relaxed);
    blocking_response(move || {
        let tools = state.runtime.list_tools_for_context(
            query.prompt.as_deref(),
            &context,
            &state.provider.granted_scopes(&context),
        );
        (
            StatusCode::OK,
            Json(json!({ "status": "ok", "tools": tools })),
        )
            .into_response()
    })
    .await
}

async fn call_tool<C: Clone + Send + Sync + 'static>(
    State(state): State<Arc<ToolState<C>>>,
    headers: HeaderMap,
    Json(mut request): Json<ToolCallRequest>,
) -> Response {
    let Some(context) = state.provider.authenticate(&headers).await else {
        return unauthorized(&state.metrics);
    };
    state
        .metrics
        .tool_call_requests
        .fetch_add(1, Ordering::Relaxed);
    let requested = request
        .params
        .as_object_mut()
        .and_then(|params| params.remove("_confirmed"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if requested && state.provider.verify_confirmation(&context, &request).await {
        request.params["_confirmed"] = json!(true);
    }
    let scopes = state.provider.granted_scopes(&context);
    let result = state
        .runtime
        .call_tool_with_scopes(request, context, &scopes)
        .await;
    match result {
        Ok(ToolCallResult { result }) => (
            StatusCode::OK,
            Json(json!({ "status": "ok", "result": result })),
        )
            .into_response(),
        Err(err) => error_response(err),
    }
}

// Synchronous stores may wait on file locks or scan a usage log.
async fn blocking_response(work: impl FnOnce() -> Response + Send + 'static) -> Response {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| storage_error())
}

async fn admin_list_skills(State(state): State<Arc<AdminState>>, headers: HeaderMap) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || match state.installed_skills.list() {
        Ok(skills) => (
            StatusCode::OK,
            Json(json!({ "status": "ok", "skills": skills })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    })
    .await
}

#[derive(Debug, Deserialize)]
struct InstallSkillRequest {
    manifest_toml: String,
    #[serde(default)]
    enabled: bool,
}

async fn admin_install_skill(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Json(request): Json<InstallSkillRequest>,
) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || {
        let metadata = match parse_skill_manifest_str(&request.manifest_toml) {
            Ok(metadata) => metadata,
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": err.to_string() })),
                )
                    .into_response();
            }
        };
        let record = InstalledSkillRecord {
            metadata,
            state: InstalledSkillState {
                installed: true,
                enabled: request.enabled,
            },
        };
        if let Err(err) = state.installed_skills.put(record) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": err.to_string() })),
            )
                .into_response();
        }
        (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response()
    })
    .await
}

async fn admin_enable_skill(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Path(skill_id): Path<String>,
) -> Response {
    update_skill_enabled(state, headers, skill_id, true).await
}

async fn admin_disable_skill(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Path(skill_id): Path<String>,
) -> Response {
    update_skill_enabled(state, headers, skill_id, false).await
}

async fn update_skill_enabled(
    state: Arc<AdminState>,
    headers: HeaderMap,
    skill_id: String,
    enabled: bool,
) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || {
        match state.installed_skills.set_enabled(&skill_id, enabled) {
            Ok(true) => {}
            Ok(false) => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({"error":"skill not found"})),
                )
                    .into_response();
            }
            Err(_) => return storage_error(),
        }
        (
            StatusCode::OK,
            Json(json!({ "status": "ok", "enabled": enabled })),
        )
            .into_response()
    })
    .await
}

async fn admin_skill_readiness(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Path(skill_id): Path<String>,
) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || {
        let Some(record) = (match state.installed_skills.get(&skill_id) {
            Ok(record) => record,
            Err(err) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": err.to_string() })),
                )
                    .into_response();
            }
        }) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "skill not found" })),
            )
                .into_response();
        };
        let mut missing = Vec::new();
        let mut present = Vec::new();
        for secret in &record.metadata.requires_secrets {
            match state.secrets.get(&skill_secret_key(&skill_id, secret)) {
                Ok(Some(_)) => present.push(secret.clone()),
                Ok(None) => missing.push(secret.clone()),
                Err(_) => return storage_error(),
            }
        }
        (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "ready": missing.is_empty(),
                "installed": record.state.installed,
                "enabled": record.state.enabled,
                "present_secrets": present,
                "missing_secrets": missing
            })),
        )
            .into_response()
    })
    .await
}

async fn admin_skill_secrets(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Path(skill_id): Path<String>,
) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || {
        let Some(record) = (match state.installed_skills.get(&skill_id) {
            Ok(record) => record,
            Err(err) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": err.to_string() })),
                )
                    .into_response();
            }
        }) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "skill not found" })),
            )
                .into_response();
        };
        let mut statuses = Vec::new();
        for secret in &record.metadata.requires_secrets {
            let Ok(value) = state.secrets.get(&skill_secret_key(&skill_id, secret)) else {
                return storage_error();
            };
            statuses.push(json!({"name": secret, "configured": value.is_some()}));
        }
        (
            StatusCode::OK,
            Json(json!({ "status": "ok", "secrets": statuses })),
        )
            .into_response()
    })
    .await
}

#[derive(Deserialize)]
struct PutSecretRequest {
    value: String,
}

async fn admin_put_skill_secret(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Path((skill_id, secret_name)): Path<(String, String)>,
    Json(request): Json<PutSecretRequest>,
) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || {
        change_secret(
            &state,
            &skill_id,
            &secret_name,
            Some(SecretValue::new(request.value)),
        )
    })
    .await
}

async fn admin_delete_skill_secret(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    Path((skill_id, secret_name)): Path<(String, String)>,
) -> Response {
    if !state.auth.authorize(&headers) {
        return unauthorized(&state.metrics);
    }
    state.metrics.admin_requests.fetch_add(1, Ordering::Relaxed);
    blocking_response(move || change_secret(&state, &skill_id, &secret_name, None)).await
}

/// Stable, length-prefixed key for hosts that resolve installed skill secrets.
pub fn skill_secret_key(skill_id: &str, name: &str) -> String {
    format!("skill:{}:{skill_id}:{name}", skill_id.len())
}

fn storage_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error":"storage operation failed"})),
    )
        .into_response()
}

fn change_secret(
    state: &AdminState,
    skill_id: &str,
    name: &str,
    value: Option<SecretValue>,
) -> Response {
    let record = match state.installed_skills.get(skill_id) {
        Ok(Some(record)) => record,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"error":"skill not found"})),
            )
                .into_response();
        }
        Err(_) => return storage_error(),
    };
    if !record
        .metadata
        .requires_secrets
        .iter()
        .any(|declared| declared == name)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"secret is not declared by this skill"})),
        )
            .into_response();
    }
    let key = skill_secret_key(skill_id, name);
    let result = match value {
        Some(value) => state.secrets.put(&key, value),
        None => state.secrets.delete(&key),
    };
    if result.is_err() {
        return storage_error();
    }
    (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response()
}

async fn metrics(State(state): State<Arc<AdminState>>) -> Json<serde_json::Value> {
    Json(json!({
        "tool_list_requests": state.metrics.tool_list_requests.load(Ordering::Relaxed),
        "tool_call_requests": state.metrics.tool_call_requests.load(Ordering::Relaxed),
        "admin_requests": state.metrics.admin_requests.load(Ordering::Relaxed),
        "unauthorized_requests": state.metrics.unauthorized_requests.load(Ordering::Relaxed)
    }))
}

fn unauthorized(metrics: &ServerMetrics) -> Response {
    metrics
        .unauthorized_requests
        .fetch_add(1, Ordering::Relaxed);
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response()
}

fn error_response(err: nexara_core::NexaraError) -> Response {
    let status = match err {
        nexara_core::NexaraError::ToolNotFound => StatusCode::NOT_FOUND,
        nexara_core::NexaraError::ToolNotAllowed => StatusCode::FORBIDDEN,
        nexara_core::NexaraError::TrustPolicyDenied(_) => StatusCode::FORBIDDEN,
        nexara_core::NexaraError::ConfirmationRequired(_) => StatusCode::CONFLICT,
        nexara_core::NexaraError::InvalidParams(_) => StatusCode::BAD_REQUEST,
        nexara_core::NexaraError::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        nexara_core::NexaraError::ExecutionFailed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        nexara_core::NexaraError::PayloadTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
        nexara_core::NexaraError::ConcurrencyLimitExceeded => StatusCode::TOO_MANY_REQUESTS,
        nexara_core::NexaraError::InvalidDescriptor(_) => StatusCode::BAD_REQUEST,
    };
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

pub fn default_installed_store(path: impl Into<PathBuf>) -> JsonFileInstalledSkillStore {
    JsonFileInstalledSkillStore::new(path)
}

pub fn memory_secret_store() -> Arc<dyn SecretStore> {
    Arc::new(MemorySecretStore::default())
}
