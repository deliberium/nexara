# Changelog

All notable changes to Nexara are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows semantic versioning once public releases begin.

## [Unreleased]

## [0.2.0] - 2026-12-16

### Added

- Added per-user HTTP tool discovery and execution with host-verified identity, scopes, approval checks and optional audit identifiers. Admin credentials remain separate in this mode.

### Security

- Shared tool credentials no longer authorize administration or confirm calls. Use separate bearer credentials and migrate skill secrets to per-skill keys.
- Remote HTTP clients require explicit `approve_tool` after host review. Conflicting discoveries and redirects are rejected. Bearer credentials are redacted from debug output.
- Policy conditions now restrict matching rules and fail closed when required facts are absent. Negated read-only clauses deny access.

### Changed

- Raised the minimum Rust version to 1.100.1 and updated dependencies, including Axum 0.8, Reqwest 0.13, TOML 1.2 and ed25519-dalek 3. Hosts using exposed Axum or Ed25519 types must upgrade those dependencies. HTTP paths and JSON fields are unchanged.
- File-backed registry and secret mutations use locked atomic replacement. JSONL ranking reads one snapshot per selection.

### Fixed

- Export confirmation rules are generated for every allowed read clause. The CLI and library documentation have separate build targets.
- Direct calls now reject disabled tools. Invalid encrypted store nonce lengths return an error instead of panicking.

## [0.1.2] - 2026-10-22

### Security

- Updated the locked QUIC, TLS, certificate trust, and crossbeam dependencies to resolve current RustSec vulnerabilities.
- Updated anyhow to fix its reported downcast unsoundness and replaced the yanked chacha20 dependency release.

### Changed

- Refreshed all Rust crate and JavaScript SDK versions to 0.1.2 without public API changes.

## [0.1.1] - 2026-05-27

### Added

- Opt-in `nexara-policy` crate for deterministic one-line policy authoring.
- Inspectable `PolicyContract` rules, selectors, diagnostics, evaluations, and matched-rule metadata in `nexara-core`.
- Semantic tool capability and effect metadata for policy-level resource/action enforcement.
- Runtime policy contract enforcement with deny-by-default behavior for tools missing semantic capability metadata.
- Signed policy contract helpers for enterprise review workflows.
- `nexara-cli` crate with policy compile, simulate, explain, sign, and verify commands.
- `policy-shop` demo for `reads orders, never refunds`.
- Policy authoring documentation and threat-model coverage.

### Changed

- Updated release packaging and publish-order validation for the new policy and CLI crates.
- Updated Nexara website and architecture diagrams to show one-line policy authoring and runtime enforcement.

### Fixed

- Runtime policy denials now emit audit records with matched-rule policy context.

## [0.1.0] - 2026-05-22

### Added

- Initial public Nexara workspace with a host-neutral facade crate.
- `nexara-core` crate with tool descriptors, call requests, call results, trust tiers, action classes, confirmation policy, registry, broker, descriptor validation, audit records, and shared errors.
- `nexara-registry` crate with signed skill index models, skill manifests, product-neutral `host_requirements`, manifest parsing, manifest SHA validation, file/HTTP index sources, and JSON installed-skill storage.
- `nexara-secrets` crate with sync and async secret-store traits, redacted `SecretValue`, memory storage, and an encrypted-file implementation.
- `nexara-remote` crate with product-neutral remote endpoint modeling, bearer auth providers, host allowlist validation, diagnostics, and HTTP list/call client helpers.
- `nexara-runtime` crate with host-provided catalogs, host executors, trust resolvers, tool selection, policy enforcement, payload limits, concurrency limits, confirmation checks, and audit emission.
- `nexara-learning` crate with bounded usage-signal event types, score adjustment configuration, and explainable learned ranking influence.
- `nexara-learning-memory`, `nexara-learning-jsonl`, and `nexara-learning-sled` storage crates for ephemeral, inspectable local, and embedded durable usage signals.
- `nexara-compat-qwen` crate for Qwen-family prompt profile detection and Qwen-style `mcpServers` config import.
- `nexara-server` crate with authenticated Axum routes for health, tool listing, tool calls, installed-skill listing, and admin skill install.
- JavaScript SDK package with typed `listTools()` and `callTool()` helpers.
- GitHub pull request template, Copilot guidance, CI workflow, release checklist, governance docs, and security policy.
- Architecture documentation with component boundaries for core, registry, remote, secrets, runtime, learning, server, and host adapters.
- Guidance for replacing legacy app-specific compatibility fields with `host_requirements`.
- Secure-by-default server authentication with explicit development no-auth mode.
- Secret redaction semantics so secret values do not implement debug-style exposure.
- Policy boundaries for action class, trust tier, confirmation, payload size, concurrency, and host allowlists.
- Signed-index fixture matrix covering valid, tampered, unsupported-host, missing-secret, and confirmation-required flows.
- Expanded Rust and JavaScript validation for remote clients, server routes, registry sources, runtime policy, facade feature exports, and SDK request behavior.
- Threat-model documentation covering signed registries, remote tools, secrets, audit, and learned usage signals.
- Release checklist for package verification and downstream host adapter validation.
- Public documentation pass for architecture, deployment, release validation, skill manifests, remote protocol, and threat model.

[Unreleased]: https://github.com/deliberium/nexara/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/deliberium/nexara/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/deliberium/nexara/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/deliberium/nexara/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/deliberium/nexara/releases/tag/v0.1.0
