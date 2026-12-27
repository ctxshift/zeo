# Inline law controls

Run from the root of the repository with the current `zeo` binary on `PATH`.
Use [the pinned Lean installation](../../README.md) for `verify check`.

```sh
zeo verify check verification/lean/tests/inline-laws/input.zeo --proofs verification/lean/tests/inline-laws/proofs -o target/inline-average
zeo verify check verification/lean/tests/inline-laws/false.zeo --proofs verification/lean/tests/inline-laws/proofs -o target/inline-false
zeo verify check verification/lean/tests/inline-laws/empty.zeo --proofs verification/lean/tests/inline-laws/proofs -o target/inline-empty
zeo verify check verification/lean/tests/inline-laws/overflow.zeo --proofs verification/lean/tests/inline-laws/proofs -o target/inline-overflow
zeo verify check verification/lean/tests/inline-laws/partial_domain.zeo --proofs verification/lean/tests/inline-laws/proofs -o target/inline-partial-domain
zeo verify export verification/lean/tests/inline-laws/effect.zeo -o target/inline-effect
```

The first command verifies symmetry, identity, and both domain witnesses.
The false property cannot prove `ensures`. The empty domain proves the
implication but fails the witness. The overflow case checks that a failed
call stays a failure even when both sides of the equality are identical.
The partial domain has a witness through short circuiting but fails on an
input where `requires` overflows. The static access is rejected at its Zeo
source location during export, before Lean runs.

Run the discovery, diagnostics, formatting, and native isolation tests with
`mise run test:rust -- --test verify_cli inline_laws`. With pinned Lean on `PATH`,
run the proof and negative controls with
`mise run test:rust -- --test verify_cli inline_laws -- --ignored`.
