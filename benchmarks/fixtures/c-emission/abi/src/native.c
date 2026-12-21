#include <stddef.h>
#include <stdint.h>

#pragma pack(push, 1)
typedef struct {
    uint8_t kind;
    uint32_t payload;
} Packet;
#pragma pack(pop)

typedef struct {
    _Alignas(8) int32_t left;
    int32_t right;
} Pair;

extern Packet increment_packet(Packet packet);

_Static_assert(sizeof(Packet) == 5 && offsetof(Packet, payload) == 1, "packed layout");
_Static_assert(sizeof(Pair) == 8 && _Alignof(Pair) == 8, "aligned layout");

int32_t inspect_packet(Packet packet, Pair pair) {
    Packet changed = increment_packet(packet);
    if (packet.kind != 5 || packet.payload != 127 || changed.kind != 5 || changed.payload != 128) {
        return 1;
    }
    return pair.left == 2 && pair.right == 34 ? 0 : 2;
}
