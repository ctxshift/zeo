#ifndef ZEO_EXAMPLE_NLOHMANN_JSON_BRIDGE_HPP
#define ZEO_EXAMPLE_NLOHMANN_JSON_BRIDGE_HPP

#include "json.hpp"

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <stdexcept>
#include <string>
#include <string_view>

namespace json_bridge {

struct BufferTooSmallError : public std::runtime_error {
    using std::runtime_error::runtime_error;
};

inline std::atomic<std::int32_t>& live_document_counter() noexcept {
    static std::atomic<std::int32_t> counter{0};
    return counter;
}

inline std::int32_t live_documents() noexcept {
    return live_document_counter().load(std::memory_order_relaxed);
}

inline const nlohmann::json& resolve_pointer(const nlohmann::json& doc, std::string_view pointer) {
    if (pointer.empty()) {
        return doc;
    }
    return doc.at(nlohmann::json::json_pointer{std::string(pointer)});
}

class JsonDocument {
public:
    explicit JsonDocument(std::string_view input)
        : doc_(nlohmann::json::parse(input.begin(), input.end())) {
        live_document_counter().fetch_add(1, std::memory_order_relaxed);
    }

    JsonDocument(const JsonDocument&) = delete;
    JsonDocument& operator=(const JsonDocument&) = delete;
    JsonDocument(JsonDocument&&) = delete;
    JsonDocument& operator=(JsonDocument&&) = delete;

    ~JsonDocument() noexcept {
        live_document_counter().fetch_sub(1, std::memory_order_relaxed);
    }

    std::int64_t get_i64(std::string_view pointer) const {
        const auto& val = resolve_pointer(doc_, pointer);
        if (!val.is_number_integer()) {
            throw nlohmann::json::type_error::create(302, "expected integer JSON value", &val);
        }
        if (val.is_number_unsigned()) {
            const auto number = val.get<std::uint64_t>();
            if (number > static_cast<std::uint64_t>(std::numeric_limits<std::int64_t>::max())) {
                throw nlohmann::json::out_of_range::create(
                    406, "unsigned integer exceeds int64_t range", &val);
            }
            return static_cast<std::int64_t>(number);
        }
        return val.get<std::int64_t>();
    }

    double get_f64(std::string_view pointer) const {
        const auto& val = resolve_pointer(doc_, pointer);
        if (!val.is_number()) {
            throw nlohmann::json::type_error::create(302, "expected numeric JSON value", &val);
        }
        return val.get<double>();
    }

    bool get_bool(std::string_view pointer) const {
        const auto& val = resolve_pointer(doc_, pointer);
        return val.get<bool>();
    }

    std::size_t array_len(std::string_view pointer) const {
        const auto& val = resolve_pointer(doc_, pointer);
        if (!val.is_array()) {
            throw nlohmann::json::type_error::create(302, "expected array JSON value", &val);
        }
        return val.size();
    }

    std::string_view get_string_view(std::string_view pointer) const {
        const auto& val = resolve_pointer(doc_, pointer);
        return std::string_view{val.get_ref<const std::string&>()};
    }

    std::size_t get_string(std::string_view pointer, std::uint8_t* out_buf, std::size_t out_cap) const {
        if (out_cap > 0 && out_buf == nullptr) {
            throw std::invalid_argument("null JSON string output buffer");
        }
        const auto str = get_string_view(pointer);
        if (out_cap < str.size()) {
            throw BufferTooSmallError("JSON string output buffer is too small");
        }
        if (!str.empty()) {
            std::memcpy(out_buf, str.data(), str.size());
        }
        return str.size();
    }

    std::size_t dump(std::int32_t indent, std::uint8_t* out_buf, std::size_t out_cap) const {
        if (out_cap > 0 && out_buf == nullptr) {
            throw std::invalid_argument("null serialized JSON output buffer");
        }
        const auto serialized = doc_.dump(indent);
        if (out_cap < serialized.size()) {
            throw BufferTooSmallError("serialized JSON output buffer is too small");
        }
        if (!serialized.empty()) {
            std::memcpy(out_buf, serialized.data(), serialized.size());
        }
        return serialized.size();
    }

private:
    nlohmann::json doc_;
};

}  // namespace json_bridge

#endif
