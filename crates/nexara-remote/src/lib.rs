use async_trait::async_trait;
use nexara_core::{ToolCallRequest, ToolCallResult, ToolDescriptor, TrustTier};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteEndpoint {
    pub base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolDiscoveryRequest {
    pub endpoint: RemoteEndpoint,
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolDiscoveryResponse {
    pub tools: Vec<ToolDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteToolDiagnostic {
    pub endpoint: String,
    pub error: String,
    pub circuit_open: bool,
}

#[async_trait]
pub trait ToolDiscovery: Send + Sync {
    async fn list_tools(
        &self,
        request: ToolDiscoveryRequest,
    ) -> anyhow::Result<ToolDiscoveryResponse>;
}

#[async_trait]
pub trait ToolExecutor: Send + Sync {
    async fn call_tool(&self, request: ToolCallRequest) -> anyhow::Result<ToolCallResult>;
}

#[async_trait]
pub trait RemoteAuthProvider: Send + Sync {
    async fn auth_header_for(&self, endpoint: &RemoteEndpoint) -> anyhow::Result<Option<String>>;
}

#[derive(Clone, Default)]
pub struct StaticBearerAuthProvider {
    token: Option<String>,
}

impl std::fmt::Debug for StaticBearerAuthProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaticBearerAuthProvider")
            .finish_non_exhaustive()
    }
}

impl StaticBearerAuthProvider {
    pub fn new(token: Option<String>) -> Self {
        Self { token }
    }
}

#[async_trait]
impl RemoteAuthProvider for StaticBearerAuthProvider {
    async fn auth_header_for(&self, _endpoint: &RemoteEndpoint) -> anyhow::Result<Option<String>> {
        Ok(self.token.as_ref().map(|token| format!("Bearer {token}")))
    }
}

#[derive(Clone)]
pub struct HttpRemoteToolClient {
    client: reqwest::Client,
    allowed_hosts: Vec<String>,
    auth: Arc<dyn RemoteAuthProvider>,
    circuit_breakers: Arc<Mutex<HashMap<String, CircuitBreakerState>>>,
    tool_routes: Arc<Mutex<HashMap<String, ToolRoute>>>,
}

struct ToolRoute {
    approved: bool,
    endpoint: RemoteEndpoint,
    descriptor: ToolDescriptor,
}

#[derive(Debug, Clone, Default)]
struct CircuitBreakerState {
    consecutive_failures: u32,
    open_until: Option<Instant>,
}

impl HttpRemoteToolClient {
    pub fn new(
        allowed_hosts: Vec<String>,
        auth: Arc<dyn RemoteAuthProvider>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(10))
                .build()?,
            allowed_hosts,
            auth,
            circuit_breakers: Arc::new(Mutex::new(HashMap::new())),
            tool_routes: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Bind host approval to the exact descriptor and endpoint returned by discovery.
    /// A new client is required to replace a pinned route.
    pub async fn approve_tool(
        &self,
        endpoint: &RemoteEndpoint,
        descriptor: &ToolDescriptor,
    ) -> anyhow::Result<()> {
        let mut routes = self.tool_routes.lock().await;
        let route = routes
            .get_mut(&descriptor.name)
            .filter(|route| {
                route.endpoint == *endpoint && route.descriptor == *descriptor && descriptor.enabled
            })
            .ok_or_else(|| anyhow::anyhow!("tool does not match an enabled discovery candidate"))?;
        route.approved = true;
        Ok(())
    }

    fn validate_endpoint(&self, endpoint: &RemoteEndpoint) -> anyhow::Result<()> {
        let parsed = reqwest::Url::parse(&endpoint.base_url)?;
        let host = parsed
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("missing remote host"))?;
        if self.allowed_hosts.is_empty() || self.allowed_hosts.iter().any(|allowed| allowed == host)
        {
            Ok(())
        } else {
            anyhow::bail!("host '{host}' is not allowlisted")
        }
    }

    async fn auth_request(
        &self,
        request: reqwest::RequestBuilder,
        endpoint: &RemoteEndpoint,
    ) -> anyhow::Result<reqwest::RequestBuilder> {
        if let Some(header) = self.auth.auth_header_for(endpoint).await? {
            Ok(request.header(reqwest::header::AUTHORIZATION, header))
        } else {
            Ok(request)
        }
    }

    async fn is_circuit_open(&self, endpoint: &RemoteEndpoint) -> bool {
        let breakers = self.circuit_breakers.lock().await;
        breakers
            .get(&endpoint.base_url)
            .and_then(|state| state.open_until)
            .is_some_and(|until| until > Instant::now())
    }

    async fn mark_failure(&self, endpoint: &RemoteEndpoint) {
        let mut breakers = self.circuit_breakers.lock().await;
        let state = breakers.entry(endpoint.base_url.clone()).or_default();
        state.consecutive_failures += 1;
        if state.consecutive_failures >= 3 {
            state.open_until = Some(Instant::now() + Duration::from_secs(30));
        }
    }

    async fn mark_success(&self, endpoint: &RemoteEndpoint) {
        self.circuit_breakers
            .lock()
            .await
            .remove(&endpoint.base_url);
    }
}

#[async_trait]
impl ToolDiscovery for HttpRemoteToolClient {
    async fn list_tools(
        &self,
        request: ToolDiscoveryRequest,
    ) -> anyhow::Result<ToolDiscoveryResponse> {
        self.validate_endpoint(&request.endpoint)?;
        if self.is_circuit_open(&request.endpoint).await {
            anyhow::bail!("remote circuit breaker is open");
        }
        let mut outbound = self.client.get(format!(
            "{}/v1/nexara/tools",
            request.endpoint.base_url.trim_end_matches('/')
        ));
        if let Some(prompt) = &request.prompt {
            outbound = outbound.query(&[("prompt", prompt)]);
        }
        outbound = self.auth_request(outbound, &request.endpoint).await?;
        let response = match outbound.send().await {
            Ok(response) => response,
            Err(err) => {
                self.mark_failure(&request.endpoint).await;
                return Err(err.into());
            }
        };
        if !response.status().is_success() {
            self.mark_failure(&request.endpoint).await;
            anyhow::bail!("remote returned {}", response.status());
        }
        let payload: serde_json::Value = response.json().await?;
        let mut tools: Vec<ToolDescriptor> =
            serde_json::from_value(payload.get("tools").cloned().unwrap_or_else(|| json!([])))?;
        let mut batch = HashMap::new();
        for tool in &mut tools {
            tool.trust_tier = TrustTier::RemoteNexara;
            nexara_core::validate_tool_descriptor(tool)?;
            let route = ToolRoute {
                approved: false,
                endpoint: request.endpoint.clone(),
                descriptor: tool.clone(),
            };
            anyhow::ensure!(
                batch.insert(tool.name.clone(), route).is_none(),
                "duplicate remote tool name"
            );
        }
        // Validate the whole response under one lock before publishing any route.
        {
            let mut routes = self.tool_routes.lock().await;
            let mut conflict = false;
            for (name, route) in &batch {
                if let Some(prior) = routes.get_mut(name) {
                    if prior.endpoint != route.endpoint {
                        conflict = true;
                    } else if prior.descriptor != route.descriptor {
                        // The approved service itself changed its contract.
                        // Retire the binding, including for all client clones.
                        prior.descriptor.enabled = false;
                        prior.approved = false;
                        conflict = true;
                    }
                }
            }
            anyhow::ensure!(
                !conflict,
                "remote tool conflicts with a pinned descriptor or endpoint"
            );
            for (name, route) in batch {
                routes.entry(name).or_insert(route);
            }
        }
        self.mark_success(&request.endpoint).await;
        Ok(ToolDiscoveryResponse { tools })
    }
}

#[async_trait]
impl ToolExecutor for HttpRemoteToolClient {
    async fn call_tool(&self, request: ToolCallRequest) -> anyhow::Result<ToolCallResult> {
        let endpoint = self
            .tool_routes
            .lock()
            .await
            .get(&request.tool)
            .filter(|route| route.approved && route.descriptor.enabled)
            .map(|route| route.endpoint.clone())
            .ok_or_else(|| anyhow::anyhow!("tool route not found"))?;
        self.validate_endpoint(&endpoint)?;
        if self.is_circuit_open(&endpoint).await {
            anyhow::bail!("remote circuit breaker is open");
        }
        let outbound = self.client.post(format!(
            "{}/v1/nexara/tools/call",
            endpoint.base_url.trim_end_matches('/')
        ));
        let outbound = self.auth_request(outbound, &endpoint).await?;
        let response = outbound.json(&request).send().await?;
        if !response.status().is_success() {
            self.mark_failure(&endpoint).await;
            anyhow::bail!("remote returned {}", response.status());
        }
        let payload: serde_json::Value = response.json().await?;
        self.mark_success(&endpoint).await;
        Ok(ToolCallResult::new(
            payload.get("result").cloned().unwrap_or_else(|| json!({})),
        ))
    }
}
