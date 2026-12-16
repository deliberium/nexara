# Remote Tool Protocol

- `GET /v1/nexara/tools`
- `POST /v1/nexara/tools/call`

Servers must not include secrets in tool descriptors.


## Review before execution

Configure an explicit host allowlist. Only use an empty list for an isolated
development client where the host deliberately permits all destinations.
The HTTP client rejects redirects and treats discoveries as candidates.
After reviewing an enabled descriptor and its endpoint, call
`client.approve_tool(&endpoint, &descriptor).await?` with those exact values.
Only expose the approved descriptor to the runtime. Keep runtime policy checks
in front of every execution.

A client's first discovery pins the descriptor and endpoint by name. Repeating
the same discovery preserves approval. A conflicting response fails as a unit
and cannot redirect an existing call. To change a binding, retire the client
and its clones and review a fresh discovery. Use separate clients for services
that intentionally expose overlapping names.

If the approved endpoint advertises a changed descriptor, the client
disables the old binding across all clones. A different endpoint claiming
the same name cannot invalidate the original service's approval.
