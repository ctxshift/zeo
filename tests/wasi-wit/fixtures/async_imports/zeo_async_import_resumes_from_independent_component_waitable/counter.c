#include <stdint.h>
#include <stdlib.h>
static uint32_t counts[2];
void record_drop(uint32_t id) { if (id == 40) ++counts[0]; else if (id == 50) ++counts[1]; else abort(); }
uint32_t count_drops(uint32_t id) { if (id == 40) return counts[0]; if (id == 50) return counts[1]; abort(); }
