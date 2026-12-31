#include <stdint.h>
static uint32_t drops;
void resource_drop_record(uint32_t id) { if (id == 40 || id == 50) ++drops; }
uint32_t resource_drop_count(void) { return drops; }
