# Deployment

Build with Rust 1.100.1. The server crate provides an Axum 0.8 router.
Your binary supplies the listener, identity service, catalog and executor.
Run behind TLS and restrict access to the public health and metrics endpoints.

## Per-user permissions

Use `router_with_identity(state, provider)`. The
[local example](../examples/local-http-server/src/main.rs) wires up both roles.

1. Implement `IdentityProvider<C>`. Verify a session or token on each request.
   Return a host-defined context with only the claims needed for the call.
   Return `None` for missing, invalid or expired credentials. Bound remote
   lookups with a timeout. Ignore unverified user and role headers.
2. Implement `granted_scopes` from that context. The default grants no scopes.
   A tool requires every scope it declares. An empty tool scope list imposes
   no scope restriction.
3. Implement `TrustPolicyResolver<C>` to choose read, write, execute and
   approval permissions. Optionally return a non-sensitive opaque ID from
   `audit_caller`. The default is `unknown`.
4. Pass the same context type to `NexaraRuntime<C>` and `HostToolExecutor<C>`.
   Check ownership, tenant and record access in the executor before acting.
   Treat all tool arguments as untrusted.
5. Set `state.auth` independently for admin routes. `ServerAuth::default()`
   denies admin access. Tool authentication never falls back to admin auth.

The runtime filters tools before ranking, even without a prompt. It checks
calls independently, so hiding a tool is never the only control. A tool
requiring approval can still appear in the list. The server removes
`params._confirmed` and treats a true value as a request to verify approval.
The provider's `verify_confirmation` defaults to false. Check a separate
approval bound to the user, tool and exact arguments, enforce expiry and
prevent reuse. The callback receives the arguments without the marker.

Missing or invalid credentials return 401, permission denials return 403,
and outstanding approval returns 409. Clients keep the same paths and JSON.
With bearer authentication, use a separate SDK client per user.

## Shared credentials

The shared `router(state)` uses `state.auth` for tools, grants only the
`read` scope and disables administration. It cannot confirm an action.
Action classes still depend on the runtime trust resolver. Use the Observe
profile for read-only deployments. Keep development no-auth disabled outside
isolated demos. Static bearer authentication requires one Authorization header
with the Bearer scheme and a nonempty token.

To migrate a shared service that needs admin routes, use a separate token
for each role. Load both from your secret manager and reject equal values.
With a `NexaraServerState<()>`, the wiring looks like this.

```rust
state.auth = ServerAuth::require(admin_token);
let tools = Arc::new(ServerAuth::require(tool_token));
let app = router_with_identity(state, tools);
```

## Existing secrets and file stores

Each skill now has its own secret keys. Before switching traffic, back up
the encrypted store and key, stop old writers and map each old name to its
intended skill IDs. Provision each declared value through the authenticated
admin API or use `nexara_server::skill_secret_key(skill_id, name)` with the
host store. Verify readiness for each skill. Keep the backup for rollback
and retire unqualified keys after verification. Nexara never copies or
falls back to a global secret automatically.

Place file stores in a private local directory that supports file locking
and atomic rename. Every writer must use the updated implementation and
the same path. Reserve the sibling `.lock` file for the store and leave it
in place. Keep keys separate from data and lock files. For distributed
deployments use transactional storage. Back up the key with the encrypted
data and restore both together.

## Local check

Run `cargo run -p nexara-example-local-http-server`. The loopback demo uses
fixed development tokens and an in-memory counter. Run these commands in a
second terminal.

```sh
url=http://127.0.0.1:3977/v1/nexara/tools
curl -i -H 'Authorization: Bearer dev-token' "$url"
curl -i -H 'Authorization: Bearer dev-token' --json '{"tool":"increment","params":{}}' "$url/call"
curl -i -H 'Authorization: Bearer dev-editor' --json '{"tool":"increment","params":{}}' "$url/call"
```

The reader sees only `status` and gets 403 for the write. The editor gets
200 and the updated count. Both accounts should get 401 on admin routes.
