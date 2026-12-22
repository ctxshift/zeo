#include <fenv.h>

extern double round_sum(double value, double delta);

double change_rounding(double value) {
    return fesetround(FE_UPWARD) == 0 ? value : -1.0;
}

int call_export_under_upward_rounding(void) {
    if (fesetround(FE_UPWARD) != 0) return 3;
    return round_sum(1.0, 0x1p-53) == 1.0 ? 0 : 4;
}
