# Bounded decimal-list parser

See the [current benchmark procedure](../../docs/parser.md).

## Initial Windows evidence

The [runtime report](../named-reports/parser-runtime-windows.json) records five samples
of one million rounds per profile with two caller modules and 16 fixed numbers
per caller. Median runtime was 0.349907 s for iteration and 0.359405 s for
shipping. This isolated fixture shows no iteration slowdown in that run; profile
order and uncontrolled host load prevent a general performance claim.

The [build report](../named-reports/parser-build-windows.json) records successful cold,
unchanged and private-edit iteration builds. An additional run with seed 8 and
17 rounds passed its independently calculated checksum; deliberately increasing
that expected checksum by one made the executable fail as required.
