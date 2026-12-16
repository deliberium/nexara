# Policy Authoring

Nexara policy authoring turns a compact human sentence into an inspectable
runtime contract.

```text
reads orders, never refunds
```

The compiler expands that intent into explicit rules over semantic capabilities:

- allow `orders.read`
- allow `orders.search`
- require confirmation for `orders.export`
- deny `refunds.create`
- deny `orders.refunds.create`

## Mental Model

Policy authoring has three steps:

1. Compile plain intent into a `PolicyContract`.
2. Simulate the contract against a catalog before exposing tools to a model.
3. Enforce the same contract at runtime and audit the matched rule.

When a policy contract is active, tools without semantic capability metadata are
denied. This is deliberate: a sentence like `reads orders, never refunds` is only
meaningful if every candidate tool can prove what capability it represents.

## Capability Names

Capability IDs are product-neutral dot-delimited paths. The final segment is the
operation; preceding segments are the resource path.

```text
orders.read
orders.refunds.create
customers.notes.read
```

Keep vendor names in tool names or publisher metadata, not capability IDs.

Hosts can pass a small alias dictionary into `PolicyCompileOptions` when their
domain has preferred terms, for example mapping `returns` to `refunds`. Aliases
are resolved before parsing so the emitted contract remains product-neutral.

## CLI

```bash
nexara policy compile "reads orders, never refunds"
nexara policy compile "reads orders, never refunds" --json
nexara policy simulate contract.json --catalog examples/policy-shop/catalog.json
nexara policy sign contract.json --key-id security-review-2026 --key-file ./policy-review.key
nexara policy verify signed-contract.json --trusted-keys ./trusted-policy-keys.json
```

## Enterprise Review

Policy contracts can be signed after review. Production hosts can verify a signed
contract before activating it in `nexara-runtime`.

## Demo

```bash
cargo run -p policy-shop -- "reads orders, never refunds"
```

The demo shows an order lookup being allowed, order export requiring
confirmation, and refund creation being denied with an explanation.

## Rule conditions

A selector identifies the tools a rule covers. Conditions can only narrow
access. If a matching rule fails a limit, the decision is deny even when
another rule allows the tool. Denials always win. Unknown condition fields
are rejected during parsing.

- `action_class_is` requires that exact action.
- `trust_tier_at_most` uses the declared order from Builtin through RemoteMcp,
  RemoteNexara, LocalExternalProcess, WasmComponent and Custom.
- `max_payload_bytes` bounds the compact JSON encoding of the parameters
  received by the runtime, including any verified confirmation marker.
- A nonempty `allowed_hosts` list requires an exact hostname match ignoring
  ASCII case. Implement `TrustPolicyResolver::target_host` from the executor's
  trusted routing table. Bind execution to that same destination.
- `requires_confirmation = true` adds an approval requirement. False cannot
  remove requirements imposed by another rule or by the runtime.

Use `PolicyContract::evaluate_request` with a `PolicyRequestContext` to test
a specific call. Catalog simulation and `evaluate_tool` deny when a required
host or payload size is unavailable. Discovery checks potential eligibility
with approval and an empty payload. Every call checks the actual request.

For example, `deny read-only orders` denies order reads and searches.
`read orders, read customers` generates an export approval rule for both
resources. Under default deny, an approved export still needs an allow rule.
