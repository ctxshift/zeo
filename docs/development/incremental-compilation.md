# Verify incremental compilation changes

Use [the incremental compilation decision](../adrs/0044-incremental-compilation.md)
to identify the reused computation, its observed inputs, and its consumers.
Use the [native cache protocol](../../.agents/skills/verify-native-cache-protocol/SKILL.md)
for changes to native caching, dependency revalidation, link slots, or output
publication.

1. Prepare a small fixture that exercises the boundary and establish a clean
   oracle. Run an unchanged warm control, a private edit, and an edit that
   changes an observed dependency. Compare diagnostics, exit status and
   observable behavior with fresh outputs for the same inputs.
2. Record which checks, generated units, tool invocations, and links actually
   ran. Verify the warm control reuses the intended results. For publication
   changes, interrupt the build and verify recovery and prior output validity.
3. Qualify representative applications and the compiler on Windows, Linux
   including WSL2, and macOS. Measure cold, unchanged, edited and reverted
   runs under comparable host, tool, flag and cache conditions. Report
   fresh-process check and linked-build times separately.

Use the [benchmark methodology](../../benchmarks/docs/methodology.md) for sample
selection and comparable measurements. Compare iteration and shipping runtime
under the same safety settings. Report missing coverage and keep results with
the benchmark output.

Keep separate observations for a compiler restart, a private body edit,
changes to exported signatures or layouts, specialization dependencies,
comptime inputs, and caller-observed async frame facts. A changed lifetime
or thread-permission contract can require a safety recheck even with identical
machine layout. A clean debug build and a failing check establish different
baselines from a warm edit. For diagnostics, record time to the first useful
diagnostic and overall check time.
