#pragma once
#include <new>
#include <stdexcept>
#include <string>

namespace demo {
struct InputError : std::runtime_error {
    using std::runtime_error::runtime_error;
};
struct ParseError : InputError {
    using InputError::InputError;
};
using ParseAlias = const volatile ParseError;
struct PrivateError : private std::exception {};
struct AllocationError : std::bad_alloc {};
using AllocationAlias = const AllocationError;
using StandardAlias = volatile std::exception;

inline int fail(int code) {
    switch (code) {
    case 1: throw ParseError("parse\xff");
    case 2: throw InputError("input");
    case 3: throw std::bad_alloc();
    case 4: throw std::runtime_error(std::string(300, 'x'));
    case 5: throw 5;
    case 6: throw std::runtime_error(std::string(256, 'y'));
    default: return 42;
    }
}

inline void ping() { throw InputError(""); }
inline int direct() noexcept { return 7; }
inline int defaulted(int value = fail(1)) noexcept { return value; }

struct Counter {
    int value;
    explicit Counter(int code) : value(fail(code)) {}
    int method(int code) const { return value + fail(code); }
    int read() const noexcept { return value; }
};
inline Counter make(int code) { return Counter(code); }
}
