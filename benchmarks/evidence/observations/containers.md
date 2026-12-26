# Generic storage, schema generation, and dispatch

See the [current benchmark procedure](../../docs/containers.md).

## Initial Windows evidence

Five-sample medians from the [dispatch report](../named-reports/containers-dispatch-windows.json),
with 30 million rounds, two modules and four fields per record (the separate
build-edit fixture has sixteen fields):

| Path | Iteration | Shipping |
| --- | ---: | ---: |
| Generic | 0.207959 s | 0.160573 s |
| Concrete | 0.205653 s | 0.160505 s |
| Dynamic | 0.229685 s | 0.161431 s |
| Manual table | 0.155914 s | 0.098221 s |

The [serializer report](../named-reports/containers-serializer-windows.json) uses 100,000
rounds: 0.475734 s iteration versus 0.304032 s shipping, about 56% slower in
iteration. This exceeds the provisional 5% target on this fixture; the report
does not hide that gap inside an average over dispatch modes.

MSVC iteration object disassembly for both dynamic and manual consumers is:

```text
mov rax, qword ptr [rcx+8]
mov rcx, qword ptr [rcx]
mov rdx, qword ptr [rax]
jmp rdx
```

This verifies an actual indirect transfer and identical consumer instructions,
not identical whole-program cost. The timings include view construction, caller
code, and arithmetic; they cannot attribute the remaining difference solely to
dynamic dispatch. Neither path allocates.

The [edit report](../named-reports/containers-build-windows.json) shows 73 objects reused
unchanged, one compiled after the private edit, two after the generic edit, and three after the
schema edit. Checking still reevaluates six specializations and two schemas when
source changes. The 16-field fixture emitted 38 specialization units.

An occupied-slot mutation that swaps the returned positions compiled successfully
but exited with verification failure before timing. The unmodified fixture passes.
