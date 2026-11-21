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

The [zeo-build SDK](zeo-build.md) would describe portable requests and expose
the final artifact's imports for inspection. A frontend may provide typed
handles and diagnostics. The operator supplies grants at launch. The runtime
checks required requests against those grants, enforces rights on actual
operations, and refuses unsupported restrictions. Optional denied operations
should return an error the program can handle.

| Operation | Proposed host behavior |
| --- | --- |
| Read or write files | Supply directory handles with separate rights and enforce containment during resolution, including links and platform-specific path redirection. |
| Accept connections | Bind the approved address and port in the host and pass a listener or incoming requests to the guest. |
| Make HTTP requests | Scope a host client to approved origins. Recheck redirects and resolved destinations. URL path policies, if supported, require HTTP-level enforcement and defined normalization. |
| Open sockets | Grant outbound protocol, IP range and port independently. Raw sockets can bypass HTTP-level restrictions, so policy inspection must surface any broader grant. |
| Use operating-system services | Expose named host operations such as clock access. OS-specific syscall filters belong to native sandbox implementations. |

## First demonstration

Build one guest containing Zeo and C calls to the same host interfaces. Run
the identical artifact on Windows and Linux (including WSL2) under two policies.
With no grants, reads and outbound connections from either language must fail.
With a read-only assets directory and a localhost listener, reads and serving
must succeed while writes, paths outside the directory, and outbound requests
still fail. Verify the actual host effects alongside the guest's return values.
Then run the decoder as a separate guest and verify that it cannot use the
application's grants. macOS is a later host target.

Today's [WASI runner](wasi-components.md) already accepts explicit directory
and environment grants. Its network grant is all-or-nothing. Fine-grained
network enforcement and the shared SDK contract are proposed features.

See the [Wasmtime security model](https://docs.wasmtime.dev/security.html)
for the engine's isolation assumptions.
