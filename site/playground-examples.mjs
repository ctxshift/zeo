export const examples = [
    {
        title: "Branching · absolute value",
        result: 17,
        source: `fn absolute(n: i32) -> i32 {
    if n < 0 { return 0 - n; }
    return n;
}

export C fn run() -> i32 {
    return absolute(-17);
}`,
    },
    {
        title: "Loops · triangular numbers",
        result: 55,
        source: `export C fn run() -> i32 {
    var total: i32 = 0;
    var n: i32 = 1;
    while n <= 10 {
        total += n;
        n += 1;
    }
    return total;
}`,
    },
    {
        title: "Recursion · Fibonacci",
        result: 21,
        source: `fn fibonacci(n: i32) -> i32 {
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
        source: `use intrinsic;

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
        source: `export C fn run() -> i32 {
    const read: i32 = 0b001;
    const write: i32 = 0b010;
    const permissions: i32 = read | write;
    return permissions & read;
}`,
    },
    {
        title: "Euclid’s greatest common divisor",
        result: 6,
        source: `fn gcd(a: i32, b: i32) -> i32 {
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
        source: `use intrinsic;

export C fn run() -> i32 {
    var nums: [i32; 4] = [10, 20, 30, 40];
    var slice = intrinsic.mem.slice_mut_from_array(&mut nums);
    const halves = intrinsic.mem.split_at_mut(move slice, 2);
    halves.0[0] += 5;
    halves.1[1] += 5;
    return nums[0] + nums[1] + nums[2] + nums[3];
}`,
    },
    {
        title: "Static SpinLock · guarded state",
        result: 42,
        source: `use intrinsic;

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
