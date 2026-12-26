---
status: proposed
---

# Proposed runtime capabilities for mixed-language programs

A distributor should be able to ship one Wasm bundle containing Zeo and
C/C++ code and let each operator decide which host resources it may use.
For example, a thumbnail service could read an image directory and answer
requests on a supplied listener. An image decoder compiled into that service
would have no independent route to the user's home directory or the network.

## Trust boundary

The unit of authority is a guest instance. Compile every untrusted dependency
to Wasm and instantiate the linked module with a trusted runtime and host
adapter. Review every import the adapter supplies, including custom callbacks.
A callback that opens arbitrary paths or loads native plugins would give the
guest those powers. The same reasoning applies to a runtime-hosted AOT build
when its machine code comes from a trusted compilation path.

Code linked into one guest can read or corrupt other code's data in shared
linear memory, change results, or misuse any grant available to that guest.
For example, a decoder in the thumbnail service could return private image
bytes over an allowed connection. To protect the application from the decoder,
instantiate the decoder with private linear memory, bounded image input and
output, and no filesystem or network grants. Bound memory and execution time
separately. The runtime, its configuration, and the host implementation are
part of the trusted computing base.

The guarantee applies at execution time. Build scripts, compiler plugins, and
other host tools that process an unknown dependency require their own build
isolation. A conventional native executable with linked C/C++ can call OS APIs
directly. Comparable enforcement there requires a platform sandbox or an
isolated process with a broker.

## Contract and enforcement

Use one statically linked app module by default. The proposed optional
`zeo-policy` package owns the request manifest, import inspection, policy
evaluation, and trusted host adapters. A distributor can select its runner or
embed it in a host. Zeo and the [zeo-build SDK](../research/zeo-build.md) can emit ordinary
Wasm without a dependency on the policy engine. The same runner can inspect
modules produced by other compilers. Launching with a different host subjects
the module to that host's policy.

1. **Inspect before execution.** Read the final module's import names and types
   and map them to reviewed host implementations. This gives an upper bound on
   possible host operations. A generic HTTP import cannot reveal the URL that
   user input will supply. Reject unrecognized imports in the policy runner.
2. **Approve before instantiation.** Read required and optional resource requests
   from the app manifest. Intersect those requests with operator grants and the
   host's supported restrictions. Fail early for missing required grants.
   Install the resulting handles and checked imports before any guest code,
   including a Wasm start function, can execute.
3. **Use the approved policy without prompting.** For example, a declared and
   approved HTTP origin allows requests to that origin. A redirect to a second
   origin needs its own grant. A directory handle can be opened once, with
   subsequent relative opens confined to that directory and its granted rights.
   Return a permission error for an out-of-scope operation, including one
   attempted through linked C/C++ code.

| Operation | Proposed host behavior |
| --- | --- |
| Read or write files | Supply directory handles with separate rights and enforce containment during resolution, including links and platform-specific path redirection. |
| Accept connections | Bind the approved address and port in the host and pass a listener or incoming requests to the guest. |
| Make HTTP requests | Scope a host client to approved origins. Recheck redirects and resolved destinations. URL path policies, if supported, require HTTP-level enforcement and defined normalization. |
| Open sockets | Grant outbound protocol, IP range and port independently. Raw sockets can bypass HTTP-level restrictions, so policy inspection must surface any broader grant. |
| Use operating-system services | Expose named host operations such as clock access. OS-specific syscall filters belong to native sandbox implementations. |

## Module layout and performance

Start with one linked module per group of code that can safely share memory
and grants. Ordinary C/C++ libraries may remain separate cached objects during
builds and link into the application's guest. A distributable bundle can also
contain additional modules. A single runtime can instantiate an untrusted
plugin with private memory and narrower grants and connect it to the app
through an explicit interface. Pass bounded values or batches of work across
that interface. A pointer into the app's memory has no meaning in the plugin's
private memory.

Before choosing defaults, compare the same release workload and verify matching
results in three layouts: native C backend, one linked guest, and the app plus
one isolated worker in the same runtime. Include a compute loop, a host operation
with and without the policy check in a controlled benchmark, and a worker called
once per record versus once per batch. Vary payload size and record calls and
bytes copied. This separates sandbox execution, host checks, and interface costs.

On Windows and Linux, time cold runtime compilation, instantiation, and the
first call separately. Measure cached startup,
steady-state throughput and tail latency, peak resident memory, and bundle
size. Record runtime and compiler versions, optimization settings, cache state,
and repeated samples alongside the [existing benchmark reports](../../benchmarks/docs/methodology.md#measurement-archive).
Use the results to choose call granularity within the required isolation model.

## First demonstration

The [read-only assets prototype](../../tools/zeo-policy/README.md) implements
directory preflight and execution for a single linked Zeo/C guest. The
listener and separate decoder described below are later steps.

Build one guest containing Zeo and C calls to the same host interfaces. Run
the identical artifact on Windows and Linux (including WSL2) under two policies.
With no grants, reads and outbound connections from either language must fail.
With a read-only assets directory and a localhost listener, reads and serving
must succeed while writes, paths outside the directory, and outbound requests
still fail. Verify the actual host effects alongside the guest's return values.
Then run the decoder as a separate guest and verify that it cannot use the
application's grants. macOS is a later host target.

Today's [WASI runner](../reference/wasi-components.md) already accepts explicit directory
and environment grants. Its network grant is all-or-nothing. Fine-grained
network enforcement and the shared SDK contract are proposed features.

See the [Wasmtime security model](https://docs.wasmtime.dev/security.html)
for the engine's isolation assumptions.
