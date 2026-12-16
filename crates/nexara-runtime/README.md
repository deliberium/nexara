# nexara-runtime

Policy-enforced Nexara runtime for assembling, listing, and calling tools.

Use `list_tools_for_context` and `call_tool_with_scopes` with verified
host context and granted scopes. The resolver supplies action permissions
and an optional opaque audit ID. The executor owns record-level checks.
The original `call_tool` has no scope argument. All paths reject disabled tools.
Supply `TrustPolicyResolver::target_host` from the same routing table used by
the executor for host conditions. Missing required hosts deny execution.
