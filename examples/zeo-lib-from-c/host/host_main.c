#include "packetlib.h"

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

_Static_assert(sizeof(PktHeader) == 20, "PktHeader ABI size mismatch");
_Static_assert(offsetof(PktHeader, status) == 0, "PktHeader.status offset mismatch");
_Static_assert(offsetof(PktHeader, version) == 4, "PktHeader.version offset mismatch");
_Static_assert(offsetof(PktHeader, kind) == 5, "PktHeader.kind offset mismatch");
_Static_assert(offsetof(PktHeader, reserved) == 6, "PktHeader.reserved offset mismatch");
_Static_assert(offsetof(PktHeader, sequence) == 8, "PktHeader.sequence offset mismatch");
_Static_assert(offsetof(PktHeader, payload_len) == 12, "PktHeader.payload_len offset mismatch");
_Static_assert(offsetof(PktHeader, checksum) == 16, "PktHeader.checksum offset mismatch");
_Static_assert(sizeof(PktBuildResult) == 16, "PktBuildResult ABI size mismatch");

#define CHECK(cond)                                                          \
    do {                                                                     \
        if (!(cond)) {                                                       \
            fprintf(stderr, "C host assertion failed at %s:%d: %s\n",        \
                    __FILE__, __LINE__, #cond);                              \
            return 1;                                                        \
        }                                                                    \
    } while (0)

int main(void) {
    CHECK(pkt_api_version() == 1);

    const uint8_t check_vec[] = "123456789";
    CHECK(pkt_crc32(check_vec, 9) == 0xCBF43926u);

    const uint8_t payload[] = "telemetry-ok";
    uint8_t frame[128];
    const PktBuildResult built = pkt_build_frame(
        PKT_KIND_DATA,
        9001u,
        payload,
        sizeof(payload) - 1u,
        frame,
        sizeof(frame)
    );
    CHECK(built.status == PKT_OK);
    CHECK(built.bytes_written == PKT_OVERHEAD_BYTES + sizeof(payload) - 1u);

    const PktHeader parsed = pkt_parse_and_verify(frame, built.bytes_written);
    CHECK(parsed.status == PKT_OK);
    CHECK(parsed.version == 1);
    CHECK(parsed.kind == PKT_KIND_DATA);
    CHECK(parsed.sequence == 9001u);
    CHECK(parsed.payload_len == (uint32_t)(sizeof(payload) - 1u));
    CHECK(memcmp(frame + PKT_HEADER_BYTES, payload, parsed.payload_len) == 0);

    // Verify empty payload keepalive frame.
    uint8_t keepalive[PKT_OVERHEAD_BYTES];
    const PktBuildResult ka = pkt_build_frame(PKT_KIND_KEEPALIVE, 42u, NULL, 0u, keepalive, sizeof(keepalive));
    CHECK(ka.status == PKT_OK);
    CHECK(ka.bytes_written == PKT_OVERHEAD_BYTES);
    const PktHeader ka_parsed = pkt_parse_and_verify(keepalive, ka.bytes_written);
    CHECK(ka_parsed.status == PKT_OK);
    CHECK(ka_parsed.kind == PKT_KIND_KEEPALIVE);
    CHECK(ka_parsed.sequence == 42u);
    CHECK(ka_parsed.payload_len == 0u);

    // Verify all checked failure statuses.
    CHECK(pkt_build_frame(PKT_KIND_DATA, 1u, payload, 12u, NULL, 64u).status == PKT_ERR_NULL_PTR);
    CHECK(pkt_build_frame(PKT_KIND_DATA, 1u, NULL, 5u, frame, 64u).status == PKT_ERR_NULL_PTR);
    CHECK(pkt_build_frame(99, 1u, payload, 4u, frame, sizeof(frame)).status == PKT_ERR_INVALID_KIND);

    uint8_t small[8];
    const PktBuildResult small_res = pkt_build_frame(PKT_KIND_ACK, 1u, payload, 4u, small, sizeof(small));
    CHECK(small_res.status == PKT_ERR_BUFFER_TOO_SMALL);
    CHECK(small_res.bytes_written == PKT_OVERHEAD_BYTES + 4u);

    CHECK(pkt_parse_and_verify(NULL, 32u).status == PKT_ERR_NULL_PTR);
    CHECK(pkt_parse_and_verify(frame, 8u).status == PKT_ERR_TRUNCATED);
    CHECK(pkt_parse_and_verify(frame, built.bytes_written - 1u).status == PKT_ERR_TRUNCATED);

    uint8_t tampered[128];
    memcpy(tampered, frame, built.bytes_written);
    tampered[0] = 0x00;
    CHECK(pkt_parse_and_verify(tampered, built.bytes_written).status == PKT_ERR_BAD_MAGIC);

    memcpy(tampered, frame, built.bytes_written);
    tampered[2] = 7;
    CHECK(pkt_parse_and_verify(tampered, built.bytes_written).status == PKT_ERR_UNSUPPORTED_VERSION);

    memcpy(tampered, frame, built.bytes_written);
    tampered[3] = 8;
    CHECK(pkt_parse_and_verify(tampered, built.bytes_written).status == PKT_ERR_INVALID_KIND);

    memcpy(tampered, frame, built.bytes_written);
    tampered[PKT_HEADER_BYTES] ^= 0x55;
    CHECK(pkt_parse_and_verify(tampered, built.bytes_written).status == PKT_ERR_BAD_CHECKSUM);

    return 0;
}
