#include "json_shim.h"

#include "json.hpp"

#include <atomic>
#include <cstring>
#include <exception>
#include <limits>
#include <memory>
#include <new>
#include <string>
#include <string_view>

using json = nlohmann::json;

static_assert(sizeof(JsonShimHandleResult) == 16, "JsonShimHandleResult size mismatch");
static_assert(sizeof(JsonShimI64Result) == 16, "JsonShimI64Result size mismatch");
static_assert(sizeof(JsonShimF64Result) == 16, "JsonShimF64Result size mismatch");
static_assert(sizeof(JsonShimBoolResult) == 8, "JsonShimBoolResult size mismatch");
static_assert(sizeof(JsonShimSizeResult) == 16, "JsonShimSizeResult size mismatch");

namespace {

std::atomic<int32_t> g_live_docs{0};

inline const json *to_doc(const uint8_t *handle) noexcept {
    return reinterpret_cast<const json *>(handle);
}

inline std::string_view to_sv(const uint8_t *bytes, size_t len) noexcept {
    if (len == 0 || bytes == nullptr) {
        return std::string_view();
    }
    return std::string_view(reinterpret_cast<const char *>(bytes), len);
}

inline const json &at_pointer(const json *doc, const uint8_t *pointer, size_t pointer_len) {
    const std::string_view sv = to_sv(pointer, pointer_len);
    if (sv.empty()) {
        return *doc;
    }
    json::json_pointer ptr{std::string(sv)};
    return doc->at(ptr);
}

template <typename Fn>
int32_t guard_json(Fn &&fn) noexcept {
    try {
        return fn();
    } catch (const json::parse_error &) {
        return JSON_SHIM_PARSE_ERROR;
    } catch (const json::type_error &) {
        return JSON_SHIM_TYPE_ERROR;
    } catch (const json::out_of_range &) {
        return JSON_SHIM_OUT_OF_RANGE;
    } catch (const std::bad_alloc &) {
        return JSON_SHIM_ALLOC_FAIL;
    } catch (const std::exception &) {
        return JSON_SHIM_UNKNOWN_ERROR;
    } catch (...) {
        return JSON_SHIM_UNKNOWN_ERROR;
    }
}

}  // namespace

extern "C" {

JsonShimHandleResult json_shim_parse(const uint8_t *input, size_t input_len) {
    JsonShimHandleResult out = {JSON_SHIM_UNKNOWN_ERROR, nullptr};
    out.status = guard_json([&]() -> int32_t {
        if (input_len > 0 && input == nullptr) {
            return JSON_SHIM_INVALID_ARG;
        }
        const std::string_view sv = to_sv(input, input_len);
        auto doc = std::make_unique<json>(json::parse(sv.begin(), sv.end()));
        out.handle = reinterpret_cast<uint8_t *>(doc.release());
        g_live_docs.fetch_add(1, std::memory_order_relaxed);
        return JSON_SHIM_OK;
    });
    if (out.status != JSON_SHIM_OK) {
        out.handle = nullptr;
    }
    return out;
}

void json_shim_destroy(uint8_t *handle) {
    if (handle == nullptr) {
        return;
    }
    try {
        delete reinterpret_cast<json *>(handle);
        g_live_docs.fetch_sub(1, std::memory_order_relaxed);
    } catch (...) {
    }
}

int32_t json_shim_live_documents(void) {
    return g_live_docs.load(std::memory_order_relaxed);
}

JsonShimI64Result json_shim_get_i64(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
) {
    JsonShimI64Result out = {JSON_SHIM_UNKNOWN_ERROR, 0};
    out.status = guard_json([&]() -> int32_t {
        if (handle == nullptr || (pointer_len > 0 && pointer == nullptr)) {
            return JSON_SHIM_INVALID_ARG;
        }
        const json &val = at_pointer(to_doc(handle), pointer, pointer_len);
        if (val.is_boolean() || (!val.is_number_integer() && !val.is_number_unsigned())) {
            throw json::type_error::create(302, "expected integer JSON value", &val);
        }
        if (val.is_number_unsigned()) {
            const uint64_t u = val.get<uint64_t>();
            if (u > static_cast<uint64_t>(std::numeric_limits<int64_t>::max())) {
                return JSON_SHIM_OUT_OF_RANGE;
            }
            out.value = static_cast<int64_t>(u);
            return JSON_SHIM_OK;
        }
        out.value = val.get<int64_t>();
        return JSON_SHIM_OK;
    });
    return out;
}

JsonShimF64Result json_shim_get_f64(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
) {
    JsonShimF64Result out = {JSON_SHIM_UNKNOWN_ERROR, 0.0};
    out.status = guard_json([&]() -> int32_t {
        if (handle == nullptr || (pointer_len > 0 && pointer == nullptr)) {
            return JSON_SHIM_INVALID_ARG;
        }
        const json &val = at_pointer(to_doc(handle), pointer, pointer_len);
        if (val.is_boolean() || !val.is_number()) {
            throw json::type_error::create(302, "expected numeric JSON value", &val);
        }
        out.value = val.get<double>();
        return JSON_SHIM_OK;
    });
    return out;
}

JsonShimBoolResult json_shim_get_bool(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
) {
    JsonShimBoolResult out = {JSON_SHIM_UNKNOWN_ERROR, 0};
    out.status = guard_json([&]() -> int32_t {
        if (handle == nullptr || (pointer_len > 0 && pointer == nullptr)) {
            return JSON_SHIM_INVALID_ARG;
        }
        const json &val = at_pointer(to_doc(handle), pointer, pointer_len);
        out.value = val.get<bool>() ? 1 : 0;
        return JSON_SHIM_OK;
    });
    return out;
}

JsonShimSizeResult json_shim_get_string(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len,
    uint8_t *out_buf,
    size_t out_cap
) {
    JsonShimSizeResult out = {JSON_SHIM_UNKNOWN_ERROR, 0};
    out.status = guard_json([&]() -> int32_t {
        if (handle == nullptr || (pointer_len > 0 && pointer == nullptr) ||
            (out_cap > 0 && out_buf == nullptr)) {
            return JSON_SHIM_INVALID_ARG;
        }
        const json &val = at_pointer(to_doc(handle), pointer, pointer_len);
        const std::string &str = val.get_ref<const std::string &>();
        out.length = str.size();
        if (out_cap < str.size()) {
            return JSON_SHIM_BUFFER_TOO_SMALL;
        }
        if (!str.empty()) {
            std::memcpy(out_buf, str.data(), str.size());
        }
        return JSON_SHIM_OK;
    });
    return out;
}

JsonShimSizeResult json_shim_array_len(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
) {
    JsonShimSizeResult out = {JSON_SHIM_UNKNOWN_ERROR, 0};
    out.status = guard_json([&]() -> int32_t {
        if (handle == nullptr || (pointer_len > 0 && pointer == nullptr)) {
            return JSON_SHIM_INVALID_ARG;
        }
        const json &val = at_pointer(to_doc(handle), pointer, pointer_len);
        if (!val.is_array()) {
            throw json::type_error::create(302, "expected array JSON value", &val);
        }
        out.length = val.size();
        return JSON_SHIM_OK;
    });
    return out;
}

JsonShimSizeResult json_shim_dump(
    const uint8_t *handle,
    int32_t indent,
    uint8_t *out_buf,
    size_t out_cap
) {
    JsonShimSizeResult out = {JSON_SHIM_UNKNOWN_ERROR, 0};
    out.status = guard_json([&]() -> int32_t {
        if (handle == nullptr || (out_cap > 0 && out_buf == nullptr)) {
            return JSON_SHIM_INVALID_ARG;
        }
        const std::string serialized = to_doc(handle)->dump(indent);
        out.length = serialized.size();
        if (out_cap < serialized.size()) {
            return JSON_SHIM_BUFFER_TOO_SMALL;
        }
        if (!serialized.empty()) {
            std::memcpy(out_buf, serialized.data(), serialized.size());
        }
        return JSON_SHIM_OK;
    });
    return out;
}

}  // extern "C"
