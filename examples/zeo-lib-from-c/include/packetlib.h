#ifndef ZEO_EXAMPLE_PACKETLIB_H
#define ZEO_EXAMPLE_PACKETLIB_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PKT_HEADER_BYTES 16U
#define PKT_TRAILER_BYTES 4U
#define PKT_OVERHEAD_BYTES 20U

enum PktKind {
    PKT_KIND_DATA = 1,
    PKT_KIND_ACK = 2,
    PKT_KIND_KEEPALIVE = 3,
};

enum PktStatus {
    PKT_OK = 0,
    PKT_ERR_NULL_PTR = 1,
    PKT_ERR_TRUNCATED = 2,
    PKT_ERR_BAD_MAGIC = 3,
    PKT_ERR_UNSUPPORTED_VERSION = 4,
    PKT_ERR_INVALID_KIND = 5,
    PKT_ERR_BAD_CHECKSUM = 6,
    PKT_ERR_BUFFER_TOO_SMALL = 7,
};

typedef struct PktHeader {
    int32_t status;
    uint8_t version;
    uint8_t kind;
    uint16_t reserved;
    uint32_t sequence;
    uint32_t payload_len;
    uint32_t checksum;
} PktHeader;

typedef struct PktBuildResult {
    int32_t status;
    size_t bytes_written;
} PktBuildResult;

int32_t pkt_api_version(void);
uint32_t pkt_crc32(const uint8_t *data, size_t len);
PktBuildResult pkt_build_frame(
    uint8_t kind,
    uint32_t sequence,
    const uint8_t *payload,
    size_t payload_len,
    uint8_t *out_buf,
    size_t out_cap
);
PktHeader pkt_parse_and_verify(const uint8_t *frame, size_t frame_len);

#ifdef __cplusplus
}
#endif

#endif
