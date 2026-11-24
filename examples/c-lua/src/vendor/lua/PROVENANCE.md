# Vendored Lua 5.4 Provenance

- **Upstream project:** Lua
- **Version:** `5.4.9`
- **Official archive:** `https://www.lua.org/ftp/lua-5.4.9.tar.gz`
- **Archive SHA-256:** `2335b6c582a52654f94612bf10d2f4672805d05329aa6568b1d8cd9e5c6fb8e6`
- **License:** MIT (`LICENSE` extracted from `doc/readme.html`)
- **Vendored files:** All `60` unmodified library `.c` and `.h` files from `src/` (excluding standalone interpreter entrypoints `lua.c`, `luac.c`, and `onelua.c`).
- **Selected header SHA-256 digests:**
  - `lua.h` (`15,949` bytes): `06138352a12f0710bc214eb3a2e134889979cadc9a7a761a4e43dafa926419af`
  - `lauxlib.h` (`9,314` bytes): `2d9e18e577a6062646268e7f7228264c28bd9b972c186e1af81b8357179c0ab4`
  - `lualib.h` (`1,116` bytes): `4ea0f67d3e467f5d6a327616e22a3c2da8e03d47a3c3660916275f2842f521ea`
  - `luaconf.h` (`21,743` bytes): `af243c94bee6d2601383e8b65ed66a0d1b4ab3b7418ff903fcd0679912160e3a`
- **Local modifications:** None. The unity-build wrapper lives in `src/native/lua_build.c`.
