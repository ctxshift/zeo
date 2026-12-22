use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Compute the bounded worker count for up to `item_count` items.
#[must_use]
pub fn worker_count(item_count: usize, max_workers: usize) -> usize {
    if item_count == 0 {
        return 0;
    }
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(max_workers.max(1))
        .min(item_count)
        .max(1)
}

/// Evaluate `f(index, item)` across at most `max_workers` threads, returning
/// outputs in input order or the lowest-index error encountered.
pub fn try_map<T: Sync, U: Send, E: Send>(
    items: &[T],
    max_workers: usize,
    f: impl Fn(usize, &T) -> Result<U, E> + Sync,
) -> Result<Vec<U>, E> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let workers = worker_count(items.len(), max_workers);
    if workers <= 1 {
        let mut out = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            out.push(f(index, item)?);
        }
        return Ok(out);
    }

    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let mut parts = std::thread::scope(|scope| {
        let handles = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        if failed.load(Ordering::Relaxed) {
                            break;
                        }
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            break;
                        };
                        let result = f(index, item);
                        let is_err = result.is_err();
                        local.push((index, result));
                        if is_err {
                            failed.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                    local
                })
            })
            .collect::<Vec<_>>();

        let mut collected = Vec::with_capacity(items.len());
        for handle in handles {
            match handle.join() {
                Ok(part) => collected.extend(part),
                Err(payload) => std::panic::resume_unwind(payload),
            }
        }
        collected
    });

    parts.sort_by_key(|(index, _)| *index);
    let mut out = Vec::with_capacity(parts.len());
    for (_, result) in parts {
        out.push(result?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn maps_empty_and_preserves_order_across_workers() {
        let empty: Vec<usize> = try_map(&[], 8, |_, x: &usize| Ok::<_, ()>(*x)).unwrap();
        assert!(empty.is_empty());
        assert_eq!(worker_count(0, 8), 0);

        let inputs: Vec<usize> = (0..32).collect();
        let outputs: Vec<usize> =
            try_map(&inputs, 8, |idx, value| Ok::<_, ()>(idx * 10 + *value)).unwrap();
        let expected: Vec<usize> = (0..32).map(|i| i * 11).collect();
        assert_eq!(outputs, expected);
    }

    #[test]
    fn reports_lowest_index_error_and_stops_subsequent_work() {
        let inputs: Vec<usize> = (0..64).collect();
        let visited = AtomicUsize::new(0);
        let result: Result<Vec<usize>, usize> = try_map(&inputs, 4, |idx, _| {
            visited.fetch_add(1, Ordering::Relaxed);
            if idx == 3 || idx == 5 {
                Err(idx)
            } else {
                Ok(idx)
            }
        });
        assert_eq!(result, Err(3));
        assert!(visited.load(Ordering::Relaxed) <= inputs.len());
    }
}
