# nexara-server

Standalone Axum server for Nexara tool listing/calling and authenticated skill
administration APIs.

Use `router_with_identity` with a host `IdentityProvider<C>` and
`NexaraRuntime<C>` for per-user access. The provider authenticates tool
requests, supplies scopes and verifies approvals. Admin routes use
`NexaraServerState.auth` separately. The shared `router` grants the read
scope and disables administration and self-approval. Use `skill_secret_key`
for host lookups and migrate existing secrets before deployment.

See the [deployment guide](https://github.com/deliberium/nexara/blob/master/docs/deployment.md)
for the two-user example and migration notes.
