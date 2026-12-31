#include <stdint.h>
#include <stdio.h>

int32_t fixture_rename_sidecar(void) {
    return rename("../../../input_law.zeo", "../../../moved_law.zeo");
}
