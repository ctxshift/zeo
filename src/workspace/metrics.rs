//! Optional process-local measurements. Nested phases are inclusive, not additive.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Default, serde::Serialize)]
struct Measurements {
    phases_seconds: BTreeMap<&'static str, f64>,
    counts: BTreeMap<&'static str, u64>,
}

thread_local! {
    static ACTIVE: RefCell<Option<(Instant, Measurements)>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
}

pub fn enable() {
    ACTIVE.with_borrow_mut(|slot| *slot = Some((Instant::now(), Measurements::default())));
}

pub fn finish(outcome: Outcome) {
    ACTIVE.with_borrow_mut(|slot| {
        if let Some((start, data)) = slot.take() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "kind": "zeo.timings.v1",
                    "success": outcome == Outcome::Success,
                    "total_seconds": start.elapsed().as_secs_f64(),
                    "phases_seconds": data.phases_seconds,
                    "counts": data.counts,
                })
            );
        }
    });
}

pub struct Phase(&'static str, Option<Instant>);

pub fn phase(name: &'static str) -> Phase {
    Phase(
        name,
        ACTIVE.with_borrow(|slot| slot.as_ref().map(|_| Instant::now())),
    )
}

impl Drop for Phase {
    fn drop(&mut self) {
        if let Some(start) = self.1 {
            ACTIVE.with_borrow_mut(|slot| {
                if let Some((_, data)) = slot {
                    *data.phases_seconds.entry(self.0).or_default() +=
                        start.elapsed().as_secs_f64();
                }
            });
        }
    }
}

pub fn count(name: &'static str, value: u64) {
    ACTIVE.with_borrow_mut(|slot| {
        if let Some((_, data)) = slot {
            *data.counts.entry(name).or_default() += value;
        }
    });
}

#[cfg(test)]
pub(crate) fn observed_count(name: &str) -> u64 {
    ACTIVE.with_borrow(|slot| {
        slot.as_ref()
            .and_then(|(_, data)| data.counts.get(name).copied())
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    fn traversal_calls(enabled: bool) -> std::time::Duration {
        if enabled {
            enable();
        }
        let started = Instant::now();
        for _ in 0..2_491 {
            for (phase_name, counters) in [
                ("generated_c_probe", 3),
                ("observation_load", 3),
                ("object_integrity", 5),
                ("link_input_digest", 2),
            ] {
                let phase = phase(phase_name);
                for _ in 0..counters {
                    count("measurement_overhead_probe", black_box(1));
                }
                drop(phase);
            }
        }
        let phase = phase("final_image_publish");
        for _ in 0..3 {
            count("measurement_overhead_probe", black_box(1));
        }
        drop(phase);
        let elapsed = started.elapsed();
        ACTIVE.with_borrow_mut(|slot| *slot = None);
        elapsed
    }

    #[test]
    fn traversal_instrumentation_overhead_is_bounded() {
        let mut enabled = Vec::new();
        let mut disabled = Vec::new();
        for _ in 0..21 {
            disabled.push(traversal_calls(false));
            enabled.push(traversal_calls(true));
        }
        enabled.sort_unstable();
        disabled.sort_unstable();
        let enabled = enabled[enabled.len() / 2];
        let disabled = disabled[disabled.len() / 2];
        let overhead = enabled.saturating_sub(disabled);
        eprintln!(
            "2,491-unit traversal instrumentation: enabled={enabled:?}, disabled={disabled:?}, overhead={overhead:?}"
        );
        assert!(overhead < std::time::Duration::from_millis(100));
    }
}
