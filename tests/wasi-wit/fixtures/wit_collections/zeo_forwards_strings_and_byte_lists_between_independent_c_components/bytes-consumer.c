#include "consumer.h"
#include <string.h>
int32_t exports_consumer_run(void) { consumer_list_u8_t in={0}, out={0}; demo_relay_ops_bounce(&in,&out); if(out.len) return -1; uint8_t bytes[3]={0,127,255}; in.ptr=bytes; in.len=3; demo_relay_ops_bounce(&in,&out); int ok=out.len==3 && memcmp(out.ptr,bytes,3)==0; consumer_list_u8_free(&out); return ok ? 42 : -2; }