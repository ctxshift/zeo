use super::{Workspace, instantiate};

#[test]
fn direct_wasm_numeric_options_and_beam_floats() {
    let source = r"
use intrinsic;
export C fn product(a: i64, b: i64) -> i64 {
    return intrinsic.num.value_or(intrinsic.num.checked_mul(a, b), 83);
}
export C fn add(a: i64, b: i64) -> i64 {
    return intrinsic.num.value_or(intrinsic.num.checked_add(a, b), 83);
}
export C fn diff(a: u32, b: u32) -> i32 {
    return if intrinsic.num.is_ok(intrinsic.num.checked_sub(a, b)) { 1 } else { 0 };
}
export C fn exact(a: i64) -> u32 {
    return intrinsic.num.value_or(intrinsic.num.exact(u32, a), 83);
}
export C fn rounded(a: i64) -> u64 {
    return intrinsic.num.to_bits(intrinsic.num.value_or(intrinsic.num.round(f64, a, intrinsic.num.nearest_even), 0.0));
}
export C fn calc(a: u64, b: u64) -> u64 {
    const x = intrinsic.num.from_bits(f64, a);
    const y = intrinsic.num.from_bits(f64, b);
    if x < y { return intrinsic.num.to_bits(-(x + y)); }
    return intrinsic.num.to_bits((x - y) / y);
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-beam-numeric");
        let (mut store, _, inst) = instantiate(&ws, source, backend, true);
        let product = inst
            .get_typed_func::<(i64, i64), i64>(&store, "product")
            .unwrap();
        for (a, b) in [
            (0, i64::MIN),
            (i64::MIN, -1),
            (-1, i64::MIN),
            (i64::MIN, 1),
            (1 << 32, 1 << 32),
            (-5, -17),
        ] {
            assert_eq!(
                product.call(&mut store, (a, b)).unwrap(),
                a.checked_mul(b).unwrap_or(83)
            );
        }
        let add = inst
            .get_typed_func::<(i64, i64), i64>(&store, "add")
            .unwrap();
        assert_eq!(add.call(&mut store, (i64::MAX, 1)).unwrap(), 83);
        let diff = inst
            .get_typed_func::<(i32, i32), i32>(&store, "diff")
            .unwrap();
        assert_eq!(diff.call(&mut store, (0, 1)).unwrap(), 0);
        assert_eq!(diff.call(&mut store, (-1, 1)).unwrap(), 1);
        let exact = inst.get_typed_func::<i64, i32>(&store, "exact").unwrap();
        for (n, want) in [(-1, 83), (1 << 32, 83), (i64::from(u32::MAX), -1)] {
            assert_eq!(exact.call(&mut store, n).unwrap(), want);
        }
        let round = inst.get_typed_func::<i64, u64>(&store, "rounded").unwrap();
        assert_eq!(
            round.call(&mut store, (1 << 53) + 1).unwrap(),
            9_007_199_254_740_992.0_f64.to_bits()
        );
        let calc = inst
            .get_typed_func::<(u64, u64), u64>(&store, "calc")
            .unwrap();
        for (x, y, want) in [(1.0_f64, 2.0_f64, -3.0_f64), (4.0, 2.0, 1.0)] {
            assert_eq!(
                calc.call(&mut store, (x.to_bits(), y.to_bits())).unwrap(),
                want.to_bits()
            );
        }
    }
}
