#ifndef ZEO_EXAMPLE_NLOHMANN_JSON_SHIM_H
#define ZEO_EXAMPLE_NLOHMANN_JSON_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define JSON_SHIM_OK 0
#define JSON_SHIM_PARSE_ERROR 1
#define JSON_SHIM_TYPE_ERROR 2
#define JSON_SHIM_OUT_OF_RANGE 3
#define JSON_SHIM_ALLOC_FAIL 4
#define JSON_SHIM_INVALID_ARG 5
#define JSON_SHIM_BUFFER_TOO_SMALL 6
#define JSON_SHIM_UNKNOWN_ERROR 7

typedef struct JsonShimHandleResult {
    int32_t status;
    uint8_t *handle;
} JsonShimHandleResult;

typedef struct JsonShimI64Result {
    int32_t status;
    int64_t value;
} JsonShimI64Result;

typedef struct JsonShimF64Result {
    int32_t status;
    double value;
} JsonShimF64Result;

typedef struct JsonShimBoolResult {
    int32_t status;
    int32_t value;
} JsonShimBoolResult;

typedef struct JsonShimSizeResult {
    int32_t status;
    size_t length;
} JsonShimSizeResult;

JsonShimHandleResult json_shim_parse(const uint8_t *input, size_t input_len);
void json_shim_destroy(uint8_t *handle);
int32_t json_shim_live_documents(void);

JsonShimI64Result json_shim_get_i64(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
);
JsonShimF64Result json_shim_get_f64(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
);
JsonShimBoolResult json_shim_get_bool(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
);
JsonShimSizeResult json_shim_get_string(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len,
    uint8_t *out_buf,
    size_t out_cap
);
JsonShimSizeResult json_shim_array_len(
    const uint8_t *handle,
    const uint8_t *pointer,
    size_t pointer_len
);
JsonShimSizeResult json_shim_dump(
    const uint8_t *handle,
    int32_t indent,
    uint8_t *out_buf,
    size_t out_cap
);

#ifdef __cplusplus
}
#endif

#endif
