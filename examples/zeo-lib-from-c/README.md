# C and C++ Hosts Embedding a Zeo Library

Self-contained reverse-interop example building a pure-Zeo binary packet codec
and IEEE 802.3 CRC-32 verifier (`packetlib`) as both a **static library** and a
**shared library**, then linking C11 (`host_main.c`) and C++17 (`host_main.cpp`)
host executables against it.

## What this example demonstrates

- **`export C fn` and `repr(C)` return records:** `src/packetlib/packetlib.zeo`
  exports `pkt_api_version`, `pkt_crc32`, `pkt_build_frame`, and
  `pkt_parse_and_verify` returning `PktBuildResult` and `PktHeader` by value
  without leaking Zeo-internal runtime symbols (`zeo_*` prefixes remain reserved).
- **Verified ABI contract:** `include/packetlib.h` matches the Zeo `repr(C)`
  structs byte for byte, checked at compile time with `_Static_assert` in C11 and
  `static_assert` in C++17.
- **Static and shared library targets:** `package.toml` defines both
  `[targets.packetlib]` (`static-library`) and `[targets.packetlib_shared]`
  (`shared-library`).

## Build, test, and run

From the repository root with mise and Python 3.11 or newer:

```sh
mise run //examples/zeo-lib-from-c:test
mise run //examples/zeo-lib-from-c:run
```

From this example directory, use `mise run test` or `mise run run`.
The test task verifies and tests the Zeo library, then builds and runs all
three hosts. The run task builds and runs the hosts.

### Manual commands

Run these commands from this example directory with Zeo on your PATH. On
Windows, use an x64 Developer PowerShell for Visual Studio.

#### Windows x64 MSVC

```powershell
# 1. Verify and test the Zeo library package
zeo fmt --check src
zeo lint --deny-warnings --target packetlib
zeo check package.toml --target packetlib
zeo check package.toml --target packetlib_shared
zeo test

# 2. Build static and shared library outputs
zeo build package.toml --target packetlib -o build/packetlib.lib
zeo build package.toml --target packetlib_shared -o build/packetlib_shared.dll

# 3. Compile, link, and run C and C++ hosts against the static library
cl /nologo /std:c11 /W4 /Iinclude /Fo:build/host_c.obj host/host_main.c build/packetlib.lib /Fe:build/host_c.exe
.\build\host_c.exe
cl /nologo /std:c++17 /EHsc /W4 /Iinclude /Fo:build/host_cpp.obj host/host_main.cpp build/packetlib.lib /Fe:build/host_cpp.exe
.\build\host_cpp.exe

# 4. Link a C host against the DLL import library (keep packetlib_shared.dll beside host_c_shared.exe)
cl /nologo /std:c11 /W4 /Iinclude /Fo:build/host_c_shared.obj host/host_main.c build/packetlib_shared.lib /Fe:build/host_c_shared.exe
.\build\host_c_shared.exe
```

#### Linux / WSL Ubuntu x64

```sh
# 1. Verify and test the Zeo library package
zeo fmt --check src
zeo lint --deny-warnings --target packetlib
zeo check package.toml --target packetlib
zeo check package.toml --target packetlib_shared
zeo test

# 2. Build static and shared library outputs
zeo build package.toml --target packetlib -o build/libpacketlib.a
zeo build package.toml --target packetlib_shared -o build/libpacketlib_shared.so

# 3. Compile, link, and run C and C++ hosts against the static library
cc -std=c11 -Wall -Wextra -Iinclude host/host_main.c build/libpacketlib.a -o build/host_c
./build/host_c
c++ -std=c++17 -Wall -Wextra -Iinclude host/host_main.cpp build/libpacketlib.a -o build/host_cpp
./build/host_cpp

# 4. Link a C host against the shared library
cc -std=c11 -Wall -Wextra -Iinclude host/host_main.c build/libpacketlib_shared.so -Wl,-rpath,'$ORIGIN' -o build/host_c_shared
./build/host_c_shared
```
