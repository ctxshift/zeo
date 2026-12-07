// Each Quick Runner snippet compiles to standalone WebAssembly and runs `export C fn run() -> i32`.
export const examples = [
    {
        title: "Branching · absolute value",
        result: 17,
        source: `// Original example result: 17.
// Note: like two's-complement signed integers generally, i32::MIN has no positive i32 inverse.
fn absolute(n: i32) -> i32 {
    if n < 0 { return 0 - n; } // flips sign on -17; non-negative inputs skip this branch
    return n;
}

// Try: replace -17 with 17 or 0.
export C fn run() -> i32 {
    return absolute(-17);
}`,
    },
    {
        title: "Loops · triangular numbers",
        result: 55,
        source: `// Original example result: 55.
// ` + "`while`" + ` checks the loop condition before each iteration.
// Try: change 10 to 4 below and predict 1 + 2 + 3 + 4 = 10.
export C fn run() -> i32 {
    var total: i32 = 0;
    var n: i32 = 1;
    while n <= 10 { // <= includes 10 in the sum
        total += n;
        n += 1;
    }
    return total;
}`,
    },
    {
        title: "Recursion · Fibonacci",
        result: 21,
        source: `// Original example result: 21.
// Base cases n == 0 and n == 1 stop recursion directly.
// Try: test fibonacci(6) for 8 (keep inputs small — naive recursion recomputes branches).
fn fibonacci(n: i32) -> i32 {
    if n < 2 { return n; }
    return fibonacci(n - 1) + fibonacci(n - 2);
}

export C fn run() -> i32 {
    return fibonacci(8);
}`,
    },
    {
        title: "Compile-time evaluation",
        result: 60,
        source: `// Original example result: 60.
// ` + "`intrinsic.comptime.eval(...)`" + ` runs pure Zeo code during compilation and embeds the constant.
// Try: pass 2 minutes to see 120 folded at compile time.
use intrinsic;

fn seconds(minutes: i32) -> i32 {
    return minutes * 60;
}

export C fn run() -> i32 {
    return intrinsic.comptime.eval(seconds(1));
}`,
    },
    {
        title: "Bit masks · test a permission",
        result: 1,
        source: `// Original example result: 1.
// ` + "`|`" + ` sets bits together; ` + "`&`" + ` masks bits and yields an integer (not a bool).
// Try: replace ` + "`& read`" + ` with ` + "`& write`" + ` to see 2 instead of 1.
export C fn run() -> i32 {
    const read: i32 = 0b001;
    const write: i32 = 0b010;
    const permissions: i32 = read | write;
    return permissions & read;
}`,
    },
    {
        title: "Euclid’s greatest common divisor",
        result: 6,
        source: `// Original example result: 6.
// Traces remainders: 48 % 18 = 12 -> 18 % 12 = 6 -> 12 % 6 = 0 (use positive inputs).
// Try: run gcd(54, 24) and predict 6.
fn gcd(a: i32, b: i32) -> i32 {
    if b == 0 { return a; }
    return gcd(b, a % b);
}

export C fn run() -> i32 {
    return gcd(48, 18);
}`,
    },
    {
        title: "Typed slices · split_at_mut",
        result: 110,
        source: `// Original example result: 110.
// ` + "`split_at_mut`" + ` consumes one mutable slice and yields two non-overlapping mutable halves:
// ` + "`halves.0`" + ` aliases indices [0, 1] and ` + "`halves.1`" + ` aliases indices [2, 3].
use intrinsic;

export C fn run() -> i32 {
    var nums: [i32; 4] = [10, 20, 30, 40];
    var slice = intrinsic.mem.slice_mut_from_array(&mut nums);
    const halves = intrinsic.mem.split_at_mut(move slice, 2);
    halves.0[0] += 5; // modifies nums[0] -> 15
    halves.1[1] += 5; // modifies nums[3] -> 45
    return nums[0] + nums[1] + nums[2] + nums[3];
}`,
    },
    {
        title: "Static SpinLock · guarded state",
        result: 42,
        source: `// Original example result: 42.
// A SpinLock hides the protected value until locked; the ` + "`SpinGuard`" + ` grants mutable access,
// and ` + "`defer`" + ` unlocks/consumes it on every return path. Each Run starts a fresh Wasm instance at 40.
use intrinsic;

static TOTAL: SpinLock<i32> = intrinsic.sync.spinlock(40);

export C fn run() -> i32 {
    var guard = intrinsic.sync.lock(&TOTAL);
    defer intrinsic.sync.unlock(move guard);
    const value = intrinsic.sync.guard_get_mut(&mut guard);
    *value += 2;
    return *value;
}`,
    },
];
