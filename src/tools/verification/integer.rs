use crate::arithmetic::integer::Integer;
use crate::check::Type;

pub(super) fn int_type(integer: Integer) -> String {
    let sign = if integer.signed { 'i' } else { 'u' };
    format!("(Zeo.IntType.{sign} {})", integer.bits)
}

pub(super) fn literal(ty: Type, value: &str) -> String {
    let Type::Integer(integer) = ty else {
        unreachable!("validated integer literal")
    };
    format!("(Zeo.Word.ofInt {} ({value}))", int_type(integer))
}

pub(super) fn binary_allowed(op: &str, lhs: Type, rhs: Type) -> bool {
    match (lhs, rhs) {
        (Type::Bool, Type::Bool) => matches!(op, "&&" | "||" | "==" | "!="),
        (Type::Integer(_), Type::Integer(_)) => match op {
            "<<" | ">>" => true,
            "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "==" | "!=" | "<" | "<=" | ">"
            | ">=" => lhs == rhs,
            _ => false,
        },
        _ => false,
    }
}

pub(super) enum Operation {
    Pure(String),
    Fallible(String),
}

pub(super) fn binary(op: &str, lhs: Type, a: &str, b: &str) -> Operation {
    let word = match op {
        "+" => return Primitive::trap("add", &[a, b]),
        "-" => return Primitive::trap("sub", &[a, b]),
        "*" => return Primitive::trap("mul", &[a, b]),
        "/" => return Primitive::trap("div", &[a, b]),
        "%" => return Primitive::trap("rem", &[a, b]),
        "<<" => return Primitive::trap("shl", &[a, b]),
        ">>" => return Primitive::trap("shr", &[a, b]),
        "==" if lhs == Type::Bool => return Operation::Pure(format!("{a} == {b}")),
        "!=" if lhs == Type::Bool => return Operation::Pure(format!("{a} != {b}")),
        "==" => "eq",
        "!=" => "ne",
        "<" => "lt",
        "<=" => "le",
        ">" => "gt",
        ">=" => "ge",
        "&" => "bitAnd",
        "|" => "bitOr",
        "^" => "bitXor",
        _ => unreachable!("validated binary operation"),
    };
    Operation::Pure(format!("Zeo.Word.{word} {a} {b}"))
}

pub(super) struct Primitive<'a> {
    mode: Mode,
    op: &'a str,
}

enum Mode {
    Trap,
    Checked,
    Wrap,
    Saturate,
}

impl<'a> Primitive<'a> {
    pub fn parse(name: &'a str) -> Option<Self> {
        let (mode, op) = name.split_once('_')?;
        let mode = match mode {
            "checked" => Mode::Checked,
            "wrapping" => Mode::Wrap,
            "saturating" => Mode::Saturate,
            _ => return None,
        };
        matches!(
            op,
            "add" | "sub" | "mul" | "div" | "rem" | "neg" | "shl" | "shr"
        )
        .then_some(Self { mode, op })
    }

    pub fn trap(op: &'a str, args: &[&str]) -> Operation {
        Self {
            mode: Mode::Trap,
            op,
        }
        .apply(args)
    }

    pub fn apply(&self, args: &[&str]) -> Operation {
        let (name, tag) = match self.op {
            "neg" => ("Neg", String::new()),
            "shl" => ("Shift", " .left".into()),
            "shr" => ("Shift", " .right".into()),
            op => ("Binary", format!(" .{op}")),
        };
        let args = args.join(" ");
        let mode = match self.mode {
            Mode::Checked => return Operation::Pure(format!("Zeo.Word.checked{name}{tag} {args}")),
            Mode::Trap => "trap",
            Mode::Wrap => "wrap",
            Mode::Saturate => "saturate",
        };
        Operation::Fallible(format!(
            "Zeo.Word.{} .{mode}{tag} {args}",
            name.to_ascii_lowercase()
        ))
    }
}
