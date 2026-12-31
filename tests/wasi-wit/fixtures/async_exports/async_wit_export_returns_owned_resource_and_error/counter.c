#include <stdint.h>
#include <stdlib.h>
static uint32_t drops;
void resource_drop_record(uint32_t id) { if (id != 42) abort(); ++drops; }
uint32_t resource_drop_count(void) { return drops; }
