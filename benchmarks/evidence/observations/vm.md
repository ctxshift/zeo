# Bounded bytecode VM

See the [current benchmark procedure](../../docs/vm.md).

## Initial Windows evidence

The [runtime report](../named-reports/vm-runtime-windows.json) records five samples of
100,000 rounds. Each round executes 400 guest instructions from 666 bytecode
bytes across two modules; the fixture has five generated source files and 745
lines. Medians are 0.118683 s iteration and 0.117376 s shipping, about 1.1% apart.
The executables are 534,016 and 153,600 bytes respectively; iteration includes
debug information. These are initial fixture observations, not aggregate results.

The [edit report](../named-reports/vm-build-windows.json) records one restarted build sample
per case, with all runtime checks enabled. The private edit recompiles one object,
the layout edit recompiles two, and unchanged builds reuse all five objects.
