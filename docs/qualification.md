# MVP qualification

**[Agent Gateway](../README.md)**  /  [All guides](guide.md)

Choose a test based on what you need to prove. Fixture, native package, managed deployment and production qualification are distinct; a passing test in one category does not certify the others.

**On this page:** [GitHub Actions checks](#github-actions-checks) · [MVP release checks](#mvp-release-checks) · [Managed gateway qualification](#managed-gateway-qualification) · [Open production qualification gates](#open-production-qualification-gates)

## GitHub Actions checks

The [CI workflow](../.github/workflows/ci.yml) runs on pull requests targeting `main`, on pushes to `main`, and on manual dispatch. It includes these checks:

- **Rust and fixtures** checks formatting, runs locked Rust tests and Clippy with warnings denied, builds the gateway, and runs the Bitwarden, installer, audit, recovery and embedded-console DOM checks with disposable state.
- **macOS native tests** runs locked Rust tests, builds the gateway, tests recovery fixtures and validates the LaunchAgent in a disposable home.
- **Container smoke** builds the image and runs `bash scripts/package-smoke.sh soulsteads-agent-gateway:ci`. It starts the packaged gateway with no network or host ports, checks the operator console, and verifies that the workload listener rejects unauthenticated access and does not serve the console.

These checks don't use production credentials or publish artifacts. The live provider, local model, and restricted deployment checks below are separate. The existence of these workflows does not indicate branch protection is enforcing them. Repository maintainers must deliberately select the stable check names in the ruleset after observing qualifying runs. Verify that the ruleset enforces the selected checks before calling the CI requirement complete.

## MVP release checks

The release was exercised on Linux with a single managed gateway, disposable operator databases, Docker workload isolation and a live GitHub read. Pi 1.8.0 ran inside the workload namespace. Local inference used the model ID `qwen38`.

| Gate | Observed behavior | Repeat the check |
| --- | --- | --- |
| Workload isolation and ingress | The mapped certificate obtained a scoped key. A second workload identity could not use it. Direct IPv4, IPv6, DNS, peer services, classifier and admin access failed. A separate positive control reached the uplink fixture that the gateway firewall blocked. | `bash scripts/production-smoke.sh IMAGE scripts/qualified-pi.sh` |
| Real agent | Pi called its gateway tool, executed the generated Python client and returned the live value `rust-lang/rust`. The harness checked the transcript for bearer keys and private PEM keys. | Same Pi qualification command |
| Execution modes and approvals | Denied routes stayed outside the agent grant. A mandatory approval and DELETE rejected auto overrides. Concurrent use of an approved receipt produced one upstream request. Altered bytes, another key, denial, revocation and expiry prevented dispatch. | `cargo test --locked` |
| Automatic model review | A live model allowed one benign action. The route-level destructive rule and agent-specific confidentiality rule each vetoed a request. The fixture suite exercised uncertain, invalid, unavailable and late responses. | `bash scripts/local-model-smoke.sh` and `cargo test --locked` |
| Contracts and typed operations | Request and response fixtures exercised planted secrets, prompt injection, oversized bodies, duplicate names, nested objects and bounded arrays. The GitHub issue adapter checked permitted state and issue number against a disposable upstream. | `cargo test --locked production::` |
| Provider custody | A real HTTPS OpenBao KV v2 instance restricted the gateway to read access. The OAuth provider fixture exercised PKCE, callback binding, consent denial, refresh, revocation, expiry, audience and scope. An enrolled Fixture Portal test account exercised session and TOTP custody and rejected a changed workflow. The test checked generated client, inventory, audit and application logs for planted secrets. | `bash scripts/openbao-smoke.sh` |
| Operator access and policy | First setup, role restrictions, scoped key lifecycle, approvals, validation, rollback, restart and audit export passed. A separate local signed-OIDC test exercised Nginx and OAuth2 Proxy in front of the gateway. | `cargo test --locked` and the Chromium command in the operator guide |
| Browser usability | Chromium exercised keyboard approval review, desktop and 320 px mobile layouts, viewer restrictions and automated accessibility checks. | [Browser test and screenshots](operator-console.md) |
| Policy plugins | A separately running Python freeze plugin blocked mutations before dispatch. A response hook received validated fields only. Invalid, oversized, late or missing plugin replies failed closed. | `cargo test --locked plugin` |
| Packaging | The legacy demo and policy-enabled Compose smokes passed. Docker and rootless Podman ran the packaged image checks. | `bash scripts/smoke.sh`, `bash scripts/smoke.sh --policy` and `bash scripts/container-smoke.sh ENGINE IMAGE` |

## Managed gateway qualification

| Capability | Observed result |
| --- | --- |
| Agent-requested enrollment | A CA-trusted leaf requested a configured workload alias over mTLS. Owner approval required fingerprint confirmation. The test exercised scoped key issuance, persistence, revocation and rejection of an untrusted leaf. |
| Credential custody | The official Bitwarden CLI retrieved a synthetic token from a disposable Vaultwarden organization and collection. The gateway injected it into an HTTPS provider request, then separately used an enrolled login for HTTP Basic and a browserless password form with a private session cookie. Rotation took effect on the next request, and expiry blocked dispatch. Gateway fixtures exercised Basic, bearer, API key, session cookie, client credentials and form login, including rejection of a changed form action or cookie path. |
| Model configuration | Chromium exercised preview, four synthetic probes, apply and rollback. Real local Qwen and a separately configured Vela risk-policy preview each admitted a benign request and vetoed the configured risk cases. |
| Operator controls | The dashboard and rule explorer passed desktop and 320 px mobile checks for real inventory counts, workload/decision filters, drill-down, queue navigation and accessibility. Browser tests also exercised owner-only vault enablement, stale edits, persistence after restart and disabling. Automated accessibility checks passed on the tested views. |
| Provider accounts | HTTPS fixtures exercised Gmail, Facebook Page and Instagram professional reads, per-account permissions and disconnect. Production vendor-account qualification requires designated accounts and app registrations. |
| Durable operations | Concurrent retries performed one upstream mutation. Reusing its ID with a changed input failed. Two distinct approvers, operation and account budgets, and identity suspension were exercised. |
| Operational recovery | Signed encrypted backup and restore, interrupted-operation reconciliation, archive acknowledgement loss, retention, SSH host key change detection, and signed-release tamper detection were exercised with disposable keys and stores. |

The model smoke requires the configured local inference server. The OpenBao check starts and removes its own TLS fixture. GitHub qualification requires outbound HTTPS from the gateway. Use the production command with the deployment site's certificate mappings and egress policy when qualifying that environment.

Operator accounts, policy and model revisions, workload enrollments, autofill enablement, connected-account metadata, operation receipts and audit events persist in SQLite. Connected-account refresh grants persist in OpenBao. Short-lived workload keys, operator sessions and pending approvals expire on restart. The original in-memory OAuth and Fixture Portal enrollments require re-enrollment after restart. Provider account qualification used synthetic credentials. Production owners supply their own PKI, IdP, OpenBao policies, approved origins and provider registrations. [Deployment](containers.md) · [Provider custody](provider-custody.md)

## Offline approved-write source check

On a source checkout, the following check uses loopback-only HTTP listeners,
a disposable operator database and a controlled local write fixture:

```sh
cargo test --locked offline_named_write_requires_approval_and_retains_audit_receipt
```

The test loads an ordinary named POST policy, confirms the production policy
loader rejects the local HTTP destination, then rewires that route only inside
`#[cfg(test)]` to the local fixture. A scoped workload requests the write, an
owner inspects and approves it, and the approved retry produces exactly one
fixture-owned receipt. A replay returns the existing succeeded operation status
without a second write. After the Gateway listeners restart with the same
operator database, the test retrieves the retained operation receipt and the
request and approval audit records, and compares their identifiers. It checks
that the audit export does not contain credentials or the fixture receipt body.
The fixture's receipt file and the Gateway's operation and audit records are
distinct evidence: the Gateway does not persist upstream response bodies.

This is a source-test-only, non-production fixture. It does not demonstrate the
packaged binary, container network isolation, mTLS workload ingress, a controlled
upstream under production destination validation, or a released image. Keep
[#5](https://github.com/soulsteads/soulsteads-agent-gateway/issues/5) open until
those deployment-specific requirements and a verified release image are covered.

## Consumer release observation (2026-12-29)

On Linux x86_64 with glibc 2.39, the official `main/install.sh` default installer
completed in a disposable private home, reported stable v0.2.0 and did not start
a service. The published `SHA256SUMS` verified the v0.2.0 Linux x86_64 archive
(`4dfe628f08166abbeeb8fb5f68215ff0eb6e481d32e3700d4f14a3013c59d4dd`); the
installed binary matched the archive's binary SHA-256
`30cc416d48dbb9b6fcf712b10bf6d60ef94f4a2ee2b05f36fbe92baff34dbcec`. The
installed binary started with the v0.2.0 example policy on isolated loopback
listeners: its console returned 200, anonymous inventory returned 401 and
inventory with the disposable admin credential returned 200. No provider request
was made. `--version` reported 0.2.0; `--help` was treated as a configuration
path and failed on that release, while current source implements help.
The v0.3.0 release was a prerelease with native archives and Debian packages.
Neither release's listed assets contained an OCI image; the public organization
package lookup returned 404 during this check, which does not rule out a private
image. No released image digest was established or published by this check.

## Open production qualification gates

The fixture and release evidence above is not a substitute for the following deployment-specific acceptance records. Keep the corresponding issue open until its remaining criteria are demonstrated. Do not use real accounts or production credentials in PR CI.

| Issue | Existing source qualification | Remaining acceptance |
| --- | --- | --- |
| [#2](https://github.com/soulsteads/soulsteads-agent-gateway/issues/2) | CI runs locked tests, packaging and recovery fixtures. | Confirm required check enforcement on main using the repository ruleset, separately from editing workflow files. |
| [#3](https://github.com/soulsteads/soulsteads-agent-gateway/issues/3) | The security policy explains how to report safely. | Confirm that a private reporting channel is enabled and monitored by maintainers. |
| [#4](https://github.com/soulsteads/soulsteads-agent-gateway/issues/4) | [Native v0.2.0 release](https://github.com/soulsteads/soulsteads-agent-gateway/releases/tag/v0.2.0) includes binary archives, Debian packages, checksums and provenance. Signed OCI image tooling and local drill are separate. | Verify a signed immutable image bundle, scan reports, SBOMs, trusted signature material and clean upgrade/rollback evidence for the exact released image. |
| [#5](https://github.com/soulsteads/soulsteads-agent-gateway/issues/5) | Existing isolation qualification covers controlled disposable fixtures and Pi. | Repeat for the intended runtime and exact verified release image with a controlled upstream, and record both allowed and denied paths. |
| [#6](https://github.com/soulsteads/soulsteads-agent-gateway/issues/6) | Disposable backup, rotation and audit drills exist. | Rehearse with the intended trust group, archive and alerting setup; measure recovery objectives and verify retired access is denied. |
| [#7](https://github.com/soulsteads/soulsteads-agent-gateway/issues/7), [#8](https://github.com/soulsteads/soulsteads-agent-gateway/issues/8) | Synthetic Gmail and Meta read adapter fixtures. | Obtain designated test accounts, approved app registration and least-privilege grants; verify isolation, lifecycle and revocation without private content. |
| [#9](https://github.com/soulsteads/soulsteads-agent-gateway/issues/9) | Uncertain mutation receipts support manual provider-evidence reconciliation. | Obtain authoritative operation-specific provider evidence before introducing a status lookup. A GitHub issue's current state does not establish a particular mutation's outcome. |
| [#10](https://github.com/soulsteads/soulsteads-agent-gateway/issues/10) | Connected-account read scopes only. | Select an explicitly approved provider and typed publishing contract; keep the operation disabled until independently qualified. |
| [#11](https://github.com/soulsteads/soulsteads-agent-gateway/issues/11) | Bounded browserless sign-in and private browser fixtures; no interactive authenticated site handoff is qualified. | Select one permitted read-only integration and designated test account; qualify human challenge completion and fail-closed boundaries before enabling it. |

Sanitize any qualification record: identify the source revision, release identity, test conditions and observed outcomes, without exposing credentials, private operator or provider account identifiers, sensitive deployment details or customer content.
