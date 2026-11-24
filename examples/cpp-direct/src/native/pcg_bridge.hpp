#ifndef ZEO_EXAMPLE_PCG_BRIDGE_HPP
#define ZEO_EXAMPLE_PCG_BRIDGE_HPP

#include <atomic>
#include <cstdint>
#include <new>
#include <stdexcept>
#include <type_traits>
#include <vector>

#include "pcg_random.hpp"

#define PCG_BRIDGE_API_VERSION 1

#ifndef PCG_BRIDGE_CAPACITY_LIMIT
#define PCG_BRIDGE_CAPACITY_LIMIT 1024
#endif

#define PCG_BRIDGE_MAX_CAPACITY (PCG_BRIDGE_CAPACITY_LIMIT)

namespace pcg_bridge {

enum class EngineKind : int32_t {
    Pcg32 = 1,
    Pcg64 = 2,
};

constexpr uint64_t kDefaultSeed = 0x853c49e6748fea9bULL;
constexpr uint64_t kDefaultStream = 0xda3e39cb94b95bdbULL;
constexpr double kUnitScale = 1.0 / 4294967296.0;

// C++17 inline functions ensure every generated adapter translation unit
// observes the same live-object counters without requiring a separate .cpp file.
inline std::atomic<int32_t> &live_stream_counter() noexcept {
    static std::atomic<int32_t> counter{0};
    return counter;
}

inline std::atomic<int32_t> &live_channel_counter() noexcept {
    static std::atomic<int32_t> counter{0};
    return counter;
}

inline int32_t active_streams() noexcept {
    return live_stream_counter().load(std::memory_order_relaxed);
}

inline int32_t active_channels() noexcept {
    return live_channel_counter().load(std::memory_order_relaxed);
}

template <class T>
inline T clamp_unit(T value) noexcept {
    if (value < T{0}) {
        return T{0};
    }
    if (value > T{1}) {
        return T{1};
    }
    return value;
}

struct UnknownProtocolFault {};

template <class T>
class SampleStream {
public:
    SampleStream(uint64_t seed, uint64_t stream, uint32_t capacity)
        : rng_(seed, stream),
          history_(),
          capacity_(capacity),
          total_draws_(0),
          last_raw_(0) {
        if (capacity == 0U) {
            throw std::invalid_argument("SampleStream capacity must be positive");
        }
        if (capacity > static_cast<uint32_t>(PCG_BRIDGE_MAX_CAPACITY)) {
            throw std::bad_alloc();
        }
        history_.reserve(static_cast<size_t>(capacity));
        live_stream_counter().fetch_add(1, std::memory_order_relaxed);
    }

    ~SampleStream() noexcept {
        live_stream_counter().fetch_sub(1, std::memory_order_relaxed);
    }

    uint32_t count() const noexcept {
        return static_cast<uint32_t>(history_.size());
    }

    uint32_t total_draws() const noexcept {
        return total_draws_;
    }

    uint32_t capacity() const noexcept {
        return capacity_;
    }

    uint32_t last_raw() const noexcept {
        return last_raw_;
    }

    T sample_range(T min_val, T max_val) {
        if (min_val > max_val) {
            throw std::invalid_argument("sample_range requires min_val <= max_val");
        }
        const uint32_t raw = rng_();
        last_raw_ = raw;
        T value{};
        if constexpr (std::is_floating_point_v<T>) {
            const double unit = static_cast<double>(raw) * kUnitScale;
            value = static_cast<T>(static_cast<double>(min_val) +
                                   unit * (static_cast<double>(max_val) - static_cast<double>(min_val)));
        } else {
            const int64_t span = static_cast<int64_t>(max_val) - static_cast<int64_t>(min_val) + 1;
            const uint64_t offset = static_cast<uint64_t>(raw) % static_cast<uint64_t>(span);
            value = static_cast<T>(static_cast<int64_t>(min_val) + static_cast<int64_t>(offset));
        }
        const size_t cap = static_cast<size_t>(capacity_);
        if (history_.size() < cap) {
            history_.push_back(value);
        } else {
            history_[static_cast<size_t>(total_draws_) % cap] = value;
        }
        total_draws_ += 1U;
        return value;
    }

    T history_at(uint32_t index) const {
        return history_.at(static_cast<size_t>(index));
    }

    uint32_t grow_capacity(uint32_t new_capacity) {
        if (new_capacity > static_cast<uint32_t>(PCG_BRIDGE_MAX_CAPACITY)) {
            throw std::bad_alloc();
        }
        if (new_capacity < capacity_) {
            throw std::invalid_argument("new_capacity must be >= capacity");
        }
        history_.reserve(static_cast<size_t>(new_capacity));
        capacity_ = new_capacity;
        return capacity_;
    }

    int32_t check_protocol(int32_t mode) const {
        if (mode == 1) {
            return 1;
        }
        if (mode == 0) {
            throw std::invalid_argument("check_protocol rejected zero mode");
        }
        throw UnknownProtocolFault{};
    }

    void reset_history() noexcept {
        history_.clear();
        total_draws_ = 0;
    }

private:
    pcg32 rng_;
    std::vector<T> history_;
    uint32_t capacity_;
    uint32_t total_draws_;
    uint32_t last_raw_;
};

class PcgChannel {
public:
    uint64_t stream_id;
    const uint64_t initial_seed;
    uint32_t draws;

    PcgChannel(uint64_t seed, uint64_t stream)
        : stream_id(stream),
          initial_seed(seed),
          draws(0),
          rng_(seed, stream) {
        live_channel_counter().fetch_add(1, std::memory_order_relaxed);
    }

    ~PcgChannel() noexcept {
        live_channel_counter().fetch_sub(1, std::memory_order_relaxed);
    }

    uint32_t next_u32() noexcept {
        draws += 1U;
        return rng_();
    }

    void advance(uint64_t delta) noexcept {
        rng_.advance(delta);
    }

    uint32_t bounded(uint32_t bound) {
        if (bound == 0U) {
            throw std::invalid_argument("bounded requires bound > 0");
        }
        draws += 1U;
        return rng_(bound);
    }

private:
    pcg32 rng_;
};

}  // namespace pcg_bridge

#endif
