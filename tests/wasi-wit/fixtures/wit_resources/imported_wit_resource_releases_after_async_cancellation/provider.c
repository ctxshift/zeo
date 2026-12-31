#include "provider.h"
#include <stdlib.h>
struct exports_demo_resourcecancel_handles_file_t { uint32_t id; };
static uint32_t drop_count[2];
exports_demo_resourcecancel_handles_own_file_t exports_demo_resourcecancel_handles_constructor_file(uint32_t id) {
  exports_demo_resourcecancel_handles_file_t *file = malloc(sizeof(*file));
  if (!file) abort();
  file->id = id;
  return exports_demo_resourcecancel_handles_file_new(file);
}
uint32_t exports_demo_resourcecancel_handles_drops(void) { return drop_count[0] * 10 + drop_count[1]; }
void exports_demo_resourcecancel_handles_file_destructor(exports_demo_resourcecancel_handles_file_t *file) {
  if (file->id != 41 && file->id != 42) abort();
  ++drop_count[file->id - 41];
  free(file);
}
