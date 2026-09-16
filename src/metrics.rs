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

pub fn start(enabled: bool) {
    if enabled {
        ACTIVE.with_borrow_mut(|slot| *slot = Some((Instant::now(), Measurements::default())));
    }
}

pub fn finish(success: bool) {
    ACTIVE.with_borrow_mut(|slot| {
        if let Some((start, data)) = slot.take() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "kind": "zeo.timings.v1", "success": success,
                    "total_seconds": start.elapsed().as_secs_f64(),
                    "phases_seconds": data.phases_seconds, "counts": data.counts,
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
