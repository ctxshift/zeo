#include "consumer.h"
#include <string.h>
int32_t exports_consumer_run(void) { consumer_string_t in={0}, out={0}; consumer_string_set(&in, ""); demo_relay_ops_bounce(&in,&out); if(out.len) return -1; consumer_string_set(&in, "A\xc3\xa9"); demo_relay_ops_bounce(&in,&out); int ok=out.len==3 && memcmp(out.ptr,"A\xc3\xa9",3)==0; consumer_string_free(&out); return ok ? 42 : -2; }
int32_t exports_consumer_run_bad_return(void) { consumer_string_t in={0}, out={0}; consumer_string_set(&in, "bad"); demo_relay_ops_bounce(&in,&out); return 0; }
int32_t exports_consumer_run_bad_input(void) { consumer_string_t in={(uint8_t*)"\xff",1}, out={0}; demo_relay_ops_bounce(&in,&out); return 0; }