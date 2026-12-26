# WASI 0.3.1 preview release gate result

See the [gate procedure and thresholds](../../docs/wasi-release-budget.md).

The archived two-host reports pass this gate. A synthetic Windows command
cold-build value of 99 seconds failed it. This gate catches large regressions;
it does not claim statistical confidence or enforce parity with C build time.
The command and custom WIT fixtures are small. The HTTP fixture returns a
static body and does not measure the full stdlib service or remote network.
WSL builds from `/mnt/c` NTFS. Windows HTTP peak working set was higher for
Zeo than C, and one WSL iteration memory sample was high; those observations
need repeat runs before setting a tighter budget. A newer SDK with native
0.3.1 startup support should replace Zeo's pinned SDK 34 patch and prompt a
fresh baseline.
