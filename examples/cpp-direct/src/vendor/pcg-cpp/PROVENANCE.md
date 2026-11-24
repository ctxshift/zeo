# Upstream Provenance: `pcg-cpp`

- **Project:** PCG C++ Random Number Generation Library (`pcg-cpp`)
- **Upstream Repository:** <https://github.com/imneme/pcg-cpp>
- **Pinned Commit:** `428802d1a5634f96bcd0705fab379ff0113bcf13`
- **License:** Dual-licensed under MIT or Apache-2.0 (`LICENSE-MIT.txt` copied verbatim from upstream)
- **Copied Files (unmodified):**
  - `include/pcg_random.hpp` -> `pcg_random.hpp`
  - `include/pcg_extras.hpp` -> `pcg_extras.hpp`
  - `include/pcg_uint128.hpp` -> `pcg_uint128.hpp`
  - `LICENSE-MIT.txt` -> `LICENSE-MIT.txt`
- **Local Modifications:** None. All upstream files are unmodified; `src/native/pcg_bridge.hpp` wraps `pcg32` in pure C++17 declarations suited to direct `cpp import`.
