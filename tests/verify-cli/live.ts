import { liveChecker } from "./checker.ts";
import { liveExports } from "./exports.ts";
import { liveModels } from "./models.ts";
import { liveSourceLaws } from "./source-laws.ts";

export const liveCases = { ...liveSourceLaws, ...liveExports, ...liveChecker, ...liveModels };

export const nativeLiveCases = new Set<string>([
    "reports_c_translation_separately_from_both_lean_audits",
    "recursive_calls_preserve_argument_callee_and_continuation_failure_order",
    "overflowing_loop_step_has_a_checked_failure_that_refutes_totality",
    "loop_guard_can_initialize_storage_used_after_a_false_test",
    "verifies_owned_updates_and_refutes_out_of_range_total_laws",
] satisfies (keyof typeof liveCases)[]);
