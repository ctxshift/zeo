# Scoped service workload

See the [current benchmark procedure](../../docs/services.md).

## Initial Windows evidence

The [runtime report](../named-reports/services-runtime-windows.json) records five samples
of 1,000 rounds, two modules, 1,024 recurrence steps per job: 14,000 task instances,
4,000 worker starts and 4,096,000 CPU steps per sample. Median runtime is 0.264265 s
iteration and 0.299000 s shipping. Thread scheduling dominates enough that this
small difference is not evidence of a consistent optimization advantage.

The [build report](../named-reports/services-build-windows.json) retains each edit's
checking, compilation and reuse evidence. The [storage report](../named-reports/services-storage-windows.json)
lists the native layout sizes by stable generated type name.

On the measured x64 ABI, the permission slot is 44 bytes, the service slot
(including nested tasks) is 1,312 bytes, and each CPU slot is 160 bytes including
40 bytes of worker bookkeeping. Two local slots plus two CPU slots total 1,676
bytes of declared executor storage per request, excluding the other storage above.
The frame edit recompiles two of five objects. The permission edit reports a
changed transfer dependency, rechecks the program and reuses all five objects.
The assertion-bearing baseline succeeds before the local-type edit is rejected.
