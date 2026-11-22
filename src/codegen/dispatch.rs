//! Plan bounded jump tables for explicit dispatch matches.
pub(super) fn jump_table_plan(
    arms: &[crate::check::Arm],
) -> Option<(Vec<Option<i128>>, i128, i128, usize)> {
    let case_values: Vec<Option<i128>> = arms
        .iter()
        .map(|arm| {
            if let Some(lit) = &arm.literal {
                Some(lit.parse::<i128>().expect("checked integer literal"))
            } else {
                arm.tag.map(|tag| tag as i128)
            }
        })
        .collect();
    let mut bounds: Option<(i128, i128)> = None;
    let mut non_default_arms = 0usize;
    for v in case_values.iter().flatten() {
        non_default_arms += 1;
        bounds = Some(match bounds {
            Some((min, max)) => (min.min(*v), max.max(*v)),
            None => (*v, *v),
        });
    }
    let (min, max) = bounds?;
    if min < i128::from(i64::MIN) || max > i128::from(i64::MAX) {
        return None;
    }
    let span = max - min;
    let dense_enough = span <= 1024 || (span <= 4096 && (non_default_arms as i128) * 8 >= span);
    if !dense_enough {
        return None;
    }
    let table_len = usize::try_from(span + 1).expect("jump table span <= 4096");
    Some((case_values, min, max, table_len))
}
