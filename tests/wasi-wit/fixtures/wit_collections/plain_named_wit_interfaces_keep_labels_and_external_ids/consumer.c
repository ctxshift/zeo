#include "consumer.h"
uint32_t exports_consumer_check(void) { return three_get(39) == 42 && consumer_run(20) == 43 ? 42 : 0; }