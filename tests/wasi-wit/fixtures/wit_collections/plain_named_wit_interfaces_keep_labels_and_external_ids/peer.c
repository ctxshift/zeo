#include "app.h"
uint32_t exports_app_run(uint32_t value) { return one_get(value) + two_get(value); }
uint32_t three_get(uint32_t key) { return key + 3; }