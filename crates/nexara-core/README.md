# nexara-core

Core product-neutral Nexara types for tool descriptors, scope/action policy,
broker selection, and audit records.

Use `evaluate_request` with trusted request facts to enforce rule conditions.
The broker calls `score_adjustments` once with eligible descriptors in order.
Existing providers can continue implementing `score_adjustment`.
