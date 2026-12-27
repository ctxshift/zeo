# Paired law controls

From the repository root, use the current Zeo CLI and the
[pinned Lean installation](../../README.md) to check the two declarations
and their domain witnesses together.

```sh
zeo verify check verification/lean/tests/paired-laws/input.zeo --proofs verification/lean/tests/paired-laws/proofs -o target/paired-laws
```

`input.zeo` contains the inline law and the private function that both laws
call. `input_law.zeo` contains the paired law. The report lists two law
identities and four audited theorems.

Run the discovery, visibility, rename, and ordinary compilation controls with
`mise run test:rust -- --test verify_cli paired_laws`. With pinned Lean on
`PATH`, run `mise run test:rust -- --test verify_cli paired_laws -- --ignored`. The
Lean test replaces the paired predicate with a false claim in a temporary
copy and checks that verification fails at the paired file's source location.
