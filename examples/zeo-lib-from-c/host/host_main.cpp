#include "packetlib.h"

#include <cstddef>
#include <cstdint>
#include <iostream>
#include <string_view>
#include <vector>

static_assert(sizeof(PktHeader) == 20, "PktHeader ABI size mismatch");
static_assert(offsetof(PktHeader, status) == 0, "PktHeader.status offset mismatch");
static_assert(offsetof(PktHeader, checksum) == 16, "PktHeader.checksum offset mismatch");
static_assert(sizeof(PktBuildResult) == 16, "PktBuildResult ABI size mismatch");

namespace {

bool require_cond(bool cond, const char *msg) {
    if (!cond) {
        std::cerr << "C++ host check failed: " << msg << "\n";
        return false;
    }
    return true;
}

}  // namespace

int main() {
    if (!require_cond(pkt_api_version() == 1, "api version")) {
        return 1;
    }

    constexpr std::string_view check_vec = "123456789";
    const uint32_t crc = pkt_crc32(
        reinterpret_cast<const uint8_t *>(check_vec.data()),
        check_vec.size()
    );
    if (!require_cond(crc == 0xCBF43926u, "IEEE CRC32 check vector")) {
        return 1;
    }

    constexpr std::string_view payload = "cpp-host-packet-payload";
    std::vector<uint8_t> buf(PKT_OVERHEAD_BYTES + payload.size());
    const PktBuildResult built = pkt_build_frame(
        PKT_KIND_ACK,
        1337u,
        reinterpret_cast<const uint8_t *>(payload.data()),
        payload.size(),
        buf.data(),
        buf.size()
    );
    if (!require_cond(built.status == PKT_OK && built.bytes_written == buf.size(), "build frame")) {
        return 1;
    }

    const PktHeader ok = pkt_parse_and_verify(buf.data(), buf.size());
    if (!require_cond(
            ok.status == PKT_OK &&
                ok.version == 1 &&
                ok.kind == PKT_KIND_ACK &&
                ok.sequence == 1337u &&
                ok.payload_len == payload.size(),
            "parse verified frame"
        )) {
        return 1;
    }

    const std::string_view decoded_payload(
        reinterpret_cast<const char *>(buf.data() + PKT_HEADER_BYTES),
        ok.payload_len
    );
    if (!require_cond(decoded_payload == payload, "decoded payload matches")) {
        return 1;
    }

    // Exercise buffer growth on BufferTooSmall and corrupt checksum rejection.
    std::vector<uint8_t> small(8);
    const PktBuildResult needed = pkt_build_frame(
        PKT_KIND_DATA,
        55u,
        reinterpret_cast<const uint8_t *>(payload.data()),
        payload.size(),
        small.data(),
        small.size()
    );
    if (!require_cond(
            needed.status == PKT_ERR_BUFFER_TOO_SMALL &&
                needed.bytes_written == PKT_OVERHEAD_BYTES + payload.size(),
            "small buffer reports needed capacity"
        )) {
        return 1;
    }

    buf.back() ^= 0x01u;
    const PktHeader bad_crc = pkt_parse_and_verify(buf.data(), buf.size());
    if (!require_cond(bad_crc.status == PKT_ERR_BAD_CHECKSUM, "tampered checksum detected")) {
        return 1;
    }

    return 0;
}
