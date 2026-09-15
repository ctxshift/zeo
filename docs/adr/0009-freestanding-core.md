# Keep the core independent of an OS and heap

The core language requires no OS, heap, or scheduler; libraries add those facilities explicitly. This constrains implicit runtime services so the same language can serve small 32-bit devices and hosted programs. Initial embedded validation targets Arm Cortex-M and RISC-V32, with Xtensa retained in the target plan. The first implementation will emit C; target toolchains remain to be selected.
