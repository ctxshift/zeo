# Compiler differential checks

The self-hosting milestone scripts for differential checks, bootstrap builds,
and replay were retired after the self-hosting cutover.

- Compare compilers against the same black-box suites with [the differential runner](../scripts/verify/differential.ts).
- Qualify release bootstrap and fixed-point evidence with [the fixed-point qualifier](../scripts/release/qualify-fixed-point.ts).
- Check verification exports and Lean proofs with the [verified parity example](../examples/verified-parity/README.md) and its runner, `examples/verified-parity/qualify.ts`.
