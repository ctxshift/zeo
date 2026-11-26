use super::Workspace;

const RESOURCE: &str = r"
use intrinsic;
local resource struct Owner { value: i32 }
fn close(owner: Owner) -> void {
    unsafe { intrinsic.ownership.assume_released(move owner); }
}
";

fn rejects(source: &str, command: &str, mode: &str) {
    let workspace = Workspace::new("nested-leases");
    workspace.write_file("input.zeo", source);
    let args = if command == "check" {
        vec![command, "input.zeo"]
    } else {
        let output = if command == "emit-c" {
            "output.c"
        } else {
            "out.exe"
        };
        vec![command, "input.zeo", "-o", output, "--runtime-checks", mode]
    };
    let result = workspace.zeo(&args);
    let diagnostic = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && diagnostic.contains("access conflicts with a live borrow"),
        "{args:?}: {diagnostic}\n{source}"
    );
}

#[test]
fn nested_lease_rejects_releasing_its_original_owner() {
    let source = format!(
        "{RESOURCE}
         fn main() -> i32 {{
             var owner = Owner {{ value: 1 }};
             const first = intrinsic.mem.lease_mut(&mut owner);
             const nested = intrinsic.mem.lease(&first);
             close(move owner);
             _ = nested;
             return 42;
         }}"
    );
    rejects(&source, "check", "on");
    for mode in ["on", "off"] {
        for command in ["emit-c", "build"] {
            rejects(&source, command, mode);
        }
    }
}

#[test]
fn nested_lease_rejects_mutating_its_original_owner() {
    let cases = [
        ("", "", "&first"),
        ("", "const stored = [first];", "&stored"),
        ("", "const stored = (first, 0);", "&stored"),
        ("", "const stored = Option.Some(first);", "&stored"),
        (
            "",
            "const stored: Result<Lease, i32> = Result.Ok(first);",
            "&stored",
        ),
        (
            "struct Holder<'a> { lease: Lease<'a>, other: i32 }",
            "const stored = Holder { lease: first, other: 0 };",
            "&stored.lease",
        ),
        (
            "enum Holder<'a> { Active(Lease<'a>), Empty }",
            "const stored = Holder.Active(first);",
            "&stored",
        ),
        (
            "fn nested<'a>(holder: &'a Lease) -> Lease<'a> { return intrinsic.mem.lease(holder); }",
            "const returned = nested(&first);",
            "&returned",
        ),
        ("", "const middle = intrinsic.mem.lease(&first);", "&middle"),
    ];
    for (declarations, storage, reference) in cases {
        let source = format!(
            "use intrinsic;
             {declarations}
             fn take(lease: Lease) -> void {{ _ = lease; }}
             fn main() -> i32 {{
                 var owner = 1;
                 const first = intrinsic.mem.lease(&owner);
                 {storage}
                 const nested = intrinsic.mem.lease({reference});
                 owner = 2;
                 take(nested);
                 return owner;
             }}"
        );
        rejects(&source, "check", "on");
    }
}

#[test]
fn nested_exclusive_leases_and_returned_leases_retain_the_first_loan() {
    for (first, second, next) in [
        (
            "lease(&owner)",
            "intrinsic.mem.lease_mut(&mut first)",
            "move nested",
        ),
        (
            "lease_mut(&mut owner)",
            "intrinsic.mem.lease_mut(&mut first)",
            "move nested",
        ),
        ("lease_mut(&mut owner)", "through_helper(&first)", "nested"),
    ] {
        let source = format!(
            "use intrinsic;
             fn through_helper<'a>(holder: &'a LeaseMut) -> Lease<'a> {{
                 return intrinsic.mem.lease(holder);
             }}
             fn main() -> i32 {{
                 var owner = 1;
                 var first = intrinsic.mem.{first};
                 const nested = {second};
                 owner = 2;
                 _ = {next};
                 return owner;
             }}"
        );
        rejects(&source, "check", "on");
    }
}

#[test]
fn original_owner_can_be_used_after_the_nested_lease_ends() {
    Workspace::new("nested-lease-end").run_program(&format!(
        "{RESOURCE}
         fn main() -> i32 {{
             var owner = Owner {{ value: 1 }};
             var first = intrinsic.mem.lease_mut(&mut owner);
             const second = intrinsic.mem.lease_mut(&mut first);
             const third = intrinsic.mem.lease(&second);
             _ = third;
             owner.value = 42;
             const answer = owner.value;
             close(move owner);
             return answer;
         }}"
    ));
}

#[test]
fn nested_lease_does_not_keep_an_unborrowed_field_live() {
    Workspace::new("projected-nested-lease").run_program(
        r"
use intrinsic;
struct Pair<'a> { left: Lease<'a>, right: Lease<'a> }
fn main() -> i32 {
    var left = 0;
    var right = 0;
    const pair = Pair { left: intrinsic.mem.lease(&left), right: intrinsic.mem.lease(&right) };
    const nested = intrinsic.mem.lease(&pair.left);
    right = 42;
    _ = nested;
    return right;
}
",
    );
}

#[test]
fn nested_lease_keeps_the_referent_loan_permissions() {
    rejects(
        r"
use intrinsic;
fn main() -> i32 {
    var owner = 42;
    const first = intrinsic.mem.lease_mut(&mut owner);
    const nested = intrinsic.mem.lease(&first);
    const answer = owner;
    _ = nested;
    return answer;
}
",
        "check",
        "on",
    );
    Workspace::new("nested-lease-permissions").run_program(
        r"
use intrinsic;
fn main() -> i32 {
    var owner = 42;
    var first = intrinsic.mem.lease(&owner);
    const nested = intrinsic.mem.lease_mut(&mut first);
    const answer = owner;
    _ = move nested;
    return answer;
}
",
    );
}

#[test]
fn returned_lease_retains_the_loan_stored_in_its_referent() {
    rejects(
        r"
use intrinsic;
struct Parent<'a> { lease: LeaseMut<'a> }
struct Child<'a> { lease: LeaseMut<'a> }
fn child<'a>(parent: &'a mut Parent<'a>) -> Child<'a> {
    const lease = intrinsic.mem.lease_mut(&mut *parent);
    return Child::<'a> { lease: move lease };
}
fn main() -> i32 {
    var owner = 1;
    var parent = Parent { lease: intrinsic.mem.lease_mut(&mut owner) };
    const nested = child(&mut parent);
    owner = 42;
    _ = move nested;
    return owner;
}
",
        "check",
        "on",
    );
}

#[test]
fn nested_lease_retains_a_slice_loan() {
    rejects(
        r"
use intrinsic;
fn main() -> i32 {
    var backing: [u8; 1] = [42];
    var allocator = intrinsic.mem.fixed(&mut backing);
    defer intrinsic.mem.end(move allocator);
    const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 42);
    const view = intrinsic.mem.slice(&buffer);
    const nested = intrinsic.mem.lease(&view);
    intrinsic.mem.release(move buffer);
    _ = nested;
    return 42;
}
",
        "check",
        "on",
    );
}

#[test]
fn deferred_access_respects_rebound_nested_leases() {
    for derivation in [
        "nested = intrinsic.mem.lease(&first);",
        "const second = intrinsic.mem.lease(&first); nested = intrinsic.mem.lease(&second);",
        "const stored = Holder { lease: first }; nested = intrinsic.mem.lease(&stored.lease);",
    ] {
        let source = format!(
            "use intrinsic;
             struct Holder<'a> {{ lease: Lease<'a> }}
             fn take(lease: Lease) -> void {{ _ = lease; }}
             fn main() -> i32 {{
                 var owner = 1;
                 var anchor = 0;
                 var nested = intrinsic.mem.lease(&anchor);
                 defer take(nested);
                 defer owner = 2;
                 const first = intrinsic.mem.lease(&owner);
                 {derivation}
                 return 42;
             }}"
        );
        rejects(&source, "check", "on");
        for mode in ["on", "off"] {
            for command in ["emit-c", "build"] {
                rejects(&source, command, mode);
            }
        }
    }
}

#[test]
fn deferred_release_respects_rebound_nested_leases() {
    rejects(
        &format!(
            "{RESOURCE}
             fn take(lease: Lease) -> void {{ _ = lease; }}
             fn main() -> i32 {{
                 var owner = Owner {{ value: 1 }};
                 const anchor = 0;
                 var nested = intrinsic.mem.lease(&anchor);
                 defer take(nested);
                 defer close(move owner);
                 const first = intrinsic.mem.lease_mut(&mut owner);
                 nested = intrinsic.mem.lease(&first);
                 return 42;
             }}"
        ),
        "check",
        "on",
    );
}

#[test]
fn error_cleanup_respects_rebound_nested_leases() {
    rejects(
        r"
use intrinsic;
fn take(lease: Lease) -> void { _ = lease; }
fn fail() -> Result<i32, i32> {
    var owner = 1;
    const anchor = 0;
    var nested = intrinsic.mem.lease(&anchor);
    defer take(nested);
    errdefer owner = 2;
    const first = intrinsic.mem.lease(&owner);
    nested = intrinsic.mem.lease(&first);
    return Result.Err(42);
}
fn main() -> i32 {
    match fail() {
        Result.Ok(value) => return value,
        Result.Err(value) => return value,
    }
}
",
        "check",
        "on",
    );
}

#[test]
fn cleanup_allows_access_after_nested_loan_use_or_rebinding() {
    for (registration, rebind) in [
        ("defer owner = 42; defer take(nested);", ""),
        (
            "defer take(nested); defer owner = 42;",
            "nested = intrinsic.mem.lease(&anchor);",
        ),
    ] {
        Workspace::new("nested-lease-cleanup-order").run_program(&format!(
            "use intrinsic;
             fn take(lease: Lease) -> void {{ _ = lease; }}
             fn main() -> i32 {{
                 var owner = 1;
                 {{
                     const anchor = 0;
                     var nested = intrinsic.mem.lease(&anchor);
                     {registration}
                     const first = intrinsic.mem.lease(&owner);
                     nested = intrinsic.mem.lease(&first);
                     {rebind}
                 }}
                 return owner;
             }}"
        ));
    }
}

#[test]
fn cleanup_follows_only_the_borrowed_field_of_a_late_referent() {
    Workspace::new("nested-lease-cleanup-projection").run_program(
        r"
use intrinsic;
struct Holder<'a> { held: Lease<'a>, unrelated: Lease<'a> }
fn take(lease: Lease) -> void { _ = lease; }
fn main() -> i32 {
    var owner = 1;
    {
        const anchor = 0;
        var nested = intrinsic.mem.lease(&anchor);
        defer take(nested);
        defer owner = 42;
        const other = 0;
        const stored = Holder {
            held: intrinsic.mem.lease(&other),
            unrelated: intrinsic.mem.lease(&owner),
        };
        nested = intrinsic.mem.lease(&stored.held);
    }
    return owner;
}
",
    );
}
