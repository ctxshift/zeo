# Offline self-hosted source distribution

A source distribution joins a specific Zeo commit and its locked Core and Std
packages with the indexed v1 C snapshot for one host. The snapshot supplies
Stage 0. Stage 0 rebuilds the archived compiler with a higher specialization
limit using only the frozen packages. This [bridge compiler](../../docs/architecture/bootstrap.md)
emits the current compiler from the bundled package cache. The install
receipt records its executable digest as `bridge_sha256`.
The current compiler emits itself twice, with the second and third C
inventories required to match byte for byte. The install uses the compiler
built from the second emission. It includes the native stdio language server,
runtime headers, compiler and package sources, libuv license notices, and
Lean semantic sources.

| Host | Native toolchain |
| --- | --- |
| `windows-x64` | x64 MSVC and Windows SDK |
| `windows-arm64` | Arm64 MSVC and Windows SDK |
| `linux-x64` | x64 GCC or Clang, GNU libc, and the system linker |
| `linux-arm64` | Arm64 GCC or Clang, GNU libc, and the system linker |
| `macos-arm64` | Apple Clang and the macOS SDK |

## Assemble a candidate

From a source checkout, supply the full commit SHA, the corresponding
indexed [v1 snapshot](../../docs/bootstrap-snapshot-v1.json) for the host,
and an already hydrated package cache. The maintainer-side packer uses Git and
the [repository Node environment](../README.md#installation-boundary). It archives the named commit and verifies the cached
package content against that commit's lock before including it. The
packer reads the selected Git tree and blobs directly so archive attributes
cannot omit or rewrite required sources.

```sh
node scripts/dev.ts release package --revision REVISION --host HOST --stage0 V1.tar --cache CACHE --out artifacts
```

The command writes the candidate archive and its SHA-256. Transfer both to
the consumer host. Authenticate the SHA-256 through the same trusted channel
as the candidate revision.

## Install

Use CMake 3.21 or newer, Ninja, and the native C toolchain in the table.
Open a native developer shell on Windows. On Unix, set `CC` to the path
or name of a native C compiler if the default `cc` is unsuitable.
Prepare the inputs before disconnecting the host or guest from the network.
The installation uses the compiler, SDK, CMake, Ninja, and the archive.
Lean is a separate input for proving laws after installation.

```sh
cmake -E sha256sum CANDIDATE.tar
cmake -E make_directory kit
cmake -E chdir kit cmake -E tar xf ../CANDIDATE.tar
cmake -DZEO_ARCHIVE=CANDIDATE.tar -DZEO_SHA256=SHA256 -DZEO_REVISION=REVISION -DZEO_HOST=HOST -DZEO_OUT=zeo-build -DZEO_PREFIX=zeo-install -P kit/release/install.cmake
```

Compare the printed digest with the authenticated value before extracting the
archive. Choose fresh build and installation directories with existing parents.
The filesystem containing the installation prefix must support an atomic
directory rename that refuses an existing destination. For example, use
Linux filesystem storage when running under WSL.
Use `-DZEO_JOBS=N` to set the Ninja parallelism.

The prefix contains `bin/zeo-dev`, `bin/zeo-lsp`, and `share/zeo`. On
Windows the executables have an `.exe` suffix. Use `share/zeo/packages`
as the offline `--package-cache` and `share/zeo/source` as the
`--runtime-root` for native builds. On Unix, native `build`, `run`, and
`test` use the system C driver and compile into a private staging directory
on each invocation.

```sh
./zeo-install/bin/zeo-dev check zeo-install/share/zeo/source/compiler/package.toml --target zeo-dev --locked --package-cache zeo-install/share/zeo/packages
```

The source archive and installed receipt identify the commit, host, frozen
snapshot, current lock, fixed-point inventory, and resulting binaries.
Keep the preceding installation and its source archive in separate
directories. To roll back, point the editor and CLI at that prefix again.

## Replay the distribution gate

Use the same candidate commit as the parity run. Collect one replay per host
above. Use the project Mac mini on macOS and explicit qualification runs on
the other hosts. Dispatch [Native compiler tests](../../.github/workflows/native-ci.yml)
with both `bootstrap_arm64` and `self_hosted_linux_arm64` enabled to prepare
the archive from the indexed inputs and run the hosted Linux Arm64 replay.
The [standalone Linux Arm64 workflow](../../.github/workflows/self-hosted-distribution-arm64.yml)
also accepts a prepared archive's HTTPS URL and digest. Select the matching
revision when dispatching either workflow.

Prepare the candidate, native tools, and pinned Lean archive
before setting up isolation. Select the asset from the
[Lean 4.24.0 release](https://github.com/leanprover/lean4/releases/tag/v4.24.0).

| Host | Lean archive | Network boundary |
| --- | --- | --- |
| `windows-x64` | `lean-4.24.0-windows.zip` | Disconnected guest with loopback only |
| `windows-arm64` | `lean-4.24.0-windows.zip` via x64 emulation during proofs | Disconnected guest with loopback only |
| `linux-x64` | `lean-4.24.0-linux.tar.zst` | Private network namespace, with `strace` installed |
| `linux-arm64` | `lean-4.24.0-linux_aarch64.tar.zst` | Private network namespace, with `strace` installed |
| `macos-arm64` | `lean-4.24.0-darwin_aarch64.tar.zst` | `sandbox-exec` network denial |

```sh
cmake -DZEO_ARCHIVE=CANDIDATE.tar -DZEO_SHA256=SHA256 -DZEO_REVISION=REVISION -DZEO_HOST=HOST -DZEO_WORK=replay -DZEO_LEAN_ARCHIVE=LEAN_ARCHIVE -P kit/release/qualify.cmake
```

If Ninja is installed behind a shim, add `-DZEO_NINJA=PATH_TO_NINJA` with the
real executable. Windows qualification checks network adapters before and
after each audited run. Configure the guest's network isolation before
starting. For a Windows development smoke on a connected host, use
`-DZEO_SMOKE=ON`. It writes a smoke receipt with unverified networking.

The replay uses a reduced native tool environment and audits child processes
from the install through rollback. It must reject a direct interpreter-named
control and an indirectly launched, arbitrarily named bundled control.
The run and package-test images have separate allowed roots and a fixed
32-digit hexadecimal stage suffix. The replay checks both roots and
rejects nearby paths before building the candidate.
It checks the compiler and package lock, exercises resolution, analysis,
graph, native builds and execution, tests, formatting, linting, and the
installed language server over stdio. Law export runs before Lean is
extracted. Proof suggestion and checking use the pinned distribution by
absolute path. The rollback rehearsal restores frozen v1 Stage 0 with its own locked
package closure before restoring the candidate. The release cutover must
also rehearse switching back to the Rust distribution.

Retain the entire `replay/evidence` directory, including process audit
outputs, dependency inventory, per-command output and exit status, and the
rollback receipt. Accept an arm only when `result.txt` reports
`result=qualified` and the full revision matches the parity evidence. The
host receipts each bind the candidate revision to its own fixed-point
inventory. The release gate needs all five host receipts.

### Hosted Windows qualification

Dispatch **Native compiler tests** on the candidate revision with
`self_hosted_windows=true`. Leave `bootstrap_arm64` and
`self_hosted_linux_arm64` false for a Windows-only run. The indexed
preparation job packages both Windows archives and passes their digests to
the `windows-2025` and `windows-11-arm` jobs. Each job verifies its
source digest and the pinned Lean archive before starting the replay.
The worker uses the direct Ninja executable from Visual Studio or the
Chocolatey Ninja package. Qualification stops during setup if neither
is installed. The worker rejects Python, Lua, Rust, and existing Zeo
tools found on the pruned native tool PATH before building. The hosted
replay stages the runner's MSVC binaries without the telemetry uploader.
The developer shell opts out of sending telemetry, and the replay sets
the same opt-out after environment pruning.

The controller keeps the Actions agent connected. It starts the replay as
a temporary standard user in a Windows job object and installs four
temporary Windows Filtering Platform rules keyed to that user's SID.
The rules block IPv4 and IPv6 at outbound connection and inbound
accept authorization. The connected controller and a descendant of
the replay user both test the same raw TCP endpoints. The endpoints
include an external IPv4 address and IPv4 and IPv6 loopback listeners on
the runner. The user must connect before and after the policy's lifetime
and receive access denied immediately before and after the replay. The
controller must retain connectivity throughout those checks. Missing
evidence, timeouts, and other socket failures fail qualification.

The WFP rules outlive the controller. The controller removes them as a
transaction only after worker termination is confirmed, including exit of
the job's remaining processes. If either termination path needs a retry,
the hosted job fails and reports the first and final cleanup statuses.
The controller reports credential, listener, policy, and account teardown
failures separately when a worker failure already exists. If
the retry also fails, the rules remain scoped to the replay SID until the
ephemeral runner is discarded. The connected baseline and restoration
probes deliberately run outside this policy and only exercise connectivity.
The persistent rules survive a Base Filtering Engine restart. The hosted
test requires a functioning filtering engine and exercises neither a
filtering engine outage nor administrative changes to its rules.

The hosted evidence artifact contains `host-evidence/result.txt`,
`host-evidence/network-controls.jsonl` in UTF-8 without a byte-order mark,
and the worker's audit evidence
under `work/replay/evidence/`. The controller writes the qualified receipt
after validating the worker receipt, the process exit, and the network
controls. It includes digests of the control log and worker receipt. The
worker receipt alone records an audited run pending network verification.

This hosted boundary covers IP traffic attributed to the replay user. The
controls exercise TCP over IPv4 and IPv6. The runner's system services and
Actions agent retain network access, so requests made by a separate
privileged service on behalf of a process fall outside the identity filter.
The disconnected guest procedure remains available for Windows qualification
with no external network interface.
