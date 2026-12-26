# WASI HTTP service benchmark

Run `mise run bench -- --wasi-http-service --load-client PATH_TO_GO_WRK
--output NEW_DIRECTORY --notes DESCRIPTION`. Use the pinned Wasm tools and a
`go-wrk` load client. The fixed 0.3.1 fixture uses the
same handwritten C HTTP adapter for Zeo and C. Zeo and C each supply the same
two trivial probe functions. Both export `wasi:http/handler@0.3.1` and respond
to `GET /` with `200` and `ok\n`. The harness validates the components and
response, starts each on the same pinned Wasmtime host, and rejects any load
client error. The default load is three sequential Zeo/C pairs per profile,
32 persistent connections and five seconds per component. Build timing excludes
toolchain setup. C build timing includes WIT binding generation. Startup is
launch to listening. Peak memory covers the Wasmtime service process (working
set on Windows, resident set on Linux). The raw reports pin compiler, SDK,
runtime, load client, source, and lock hashes. Use these results for the static
reply fixture on the same host and filesystem. The fixture exercises neither a
full application server nor remote network behavior.

See the [historical measurements](../evidence/observations/wasi-http-service.md).
