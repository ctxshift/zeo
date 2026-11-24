# Upstream Provenance: `nlohmann/json`

- **Project:** JSON for Modern C++ (`nlohmann/json`)
- **Upstream Repository:** <https://github.com/nlohmann/json>
- **Pinned Tag / Commit:** `v3.12.0` (`55f93686c01528224f448c19128836e7df245f72`)
- **License:** MIT (`LICENSE.MIT` copied verbatim from upstream)
- **Copied Files (unmodified):**
  - `single_include/nlohmann/json.hpp` -> `json.hpp`
  - `LICENSE.MIT` -> `LICENSE.MIT`
- **Local Modifications:** None. `src/native/json_shim.cpp` catches C++ exceptions (`nlohmann::json::parse_error`, `type_error`, `out_of_range`, `std::bad_alloc`, `std::exception`, `...`) before returning across the C ABI.
