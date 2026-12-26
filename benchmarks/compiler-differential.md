# Compiler differential checks

The Rust compiler remains the independent reference during cutover. For
current comparison commands, use the [black-box compiler comparison](../docs/development/compiler-differential.md).
The [historical compiler-driver runner](../docs/development/compiler-differential.md#compiler-driver-smoke-check)
replays the earlier source-stage checks.

- Qualify bootstrap and fixed-point evidence with the [fixed-point procedure](../scripts/self-hosted-release/fixed-point.md).
- Check verification exports and Lean proofs with the [verified parity example](../examples/verified-parity/README.md).
- Follow the [cutover runbook](../scripts/self-hosted-release/cutover.md) for the default compiler decision and rollback requirements.
