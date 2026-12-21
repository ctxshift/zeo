#include <stdint.h>
#include <stdio.h>
#include "witness.h"

int32_t witness_offset(void) {
    return WITNESS_OFFSET;
}

int32_t witness_print(int32_t value) {
    extern int zeo_process_argc;
    extern char **zeo_process_argv;
    printf("%d\n", value);
    if (zeo_process_argc > 1) {
        puts(zeo_process_argv[1]);
    }
    return 0;
}
