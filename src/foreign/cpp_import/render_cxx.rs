use super::{Binding, ClassOperation, ValueType};
use std::fmt::Write as _;

pub fn adapter(binding: &Binding) -> Result<String, String> {
    adapter_unit(&[binding])
}

/// Render wrappers for a single header into one C++ translation unit.
pub fn adapter_unit(bindings: &[&Binding]) -> Result<String, String> {
    let header = super::canonical_key(
        &bindings
            .first()
            .ok_or("C++ adapter unit requires a binding")?
            .header,
    )?;
    for binding in &bindings[1..] {
        if super::canonical_key(&binding.header)? != header {
            return Err("C++ adapter unit requires bindings from the same header".into());
        }
    }
    let header = header.display().to_string().replace('\\', "/");
    if header.contains('"') {
        return Err("C++ header path cannot contain a quote".into());
    }

    let mut source = String::from("#include <cstdint>\n#include <cstddef>\n");
    if bindings.iter().any(|binding| {
        binding.function.may_throw
            || matches!(binding.operation, Some(ClassOperation::Constructor(_)))
    }) {
        source.push_str("#include <exception>\n#include <new>\n");
    }
    if bindings
        .iter()
        .any(|binding| matches!(binding.operation, Some(ClassOperation::Release(_))))
    {
        source.push_str("#include <type_traits>\n");
    }
    let _ = writeln!(source, "#include \"{header}\"");
    for binding in bindings {
        source.push_str(&wrapper(binding)?);
    }
    Ok(source)
}

fn wrapper(binding: &Binding) -> Result<String, String> {
    if let Some(operation) = &binding.operation {
        return class_adapter(binding, operation);
    }
    let result = cpp_type(&binding.function.result)?;
    let parameters = binding
        .function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| cpp_type(ty).map(|ty| format!("{ty} p{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let arguments = (0..binding.function.parameters.len())
        .map(|index| format!("p{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let call = format!("{}({arguments})", binding.cxx_name);
    let body = if result == "void" {
        format!("{call};")
    } else {
        format!("return {call};")
    };
    if binding.function.may_throw {
        let outcome = format!("zcpp_outcome_{}", binding.link_name);
        let value_field = if result == "void" {
            String::new()
        } else {
            format!(" {result} value;")
        };
        let success = if result == "void" {
            format!("{call}; return {{0}};")
        } else {
            format!("return {{0, {call}}};")
        };
        let failure = |code| {
            if result == "void" {
                format!("return {{{code}}};")
            } else {
                format!("return {{{code}, {{}}}};")
            }
        };
        return Ok(format!(
            "struct {outcome} {{ int32_t error;{value_field} }};\nextern \"C\" {outcome} {}({}) noexcept {{ try {{ {success} }} catch (const std::bad_alloc&) {{ {} }} catch (const std::exception&) {{ {} }} catch (...) {{ {} }} }}\n",
            binding.link_name,
            parameters.join(", "),
            failure(1),
            failure(2),
            failure(3)
        ));
    }
    Ok(format!(
        "extern \"C\" {result} {}({}) noexcept {{ {body} }}\n",
        binding.link_name,
        parameters.join(", ")
    ))
}

fn class_adapter(binding: &Binding, operation: &ClassOperation) -> Result<String, String> {
    let parameters = binding
        .function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| cpp_type(ty).map(|ty| format!("{ty} p{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let arguments = (0..parameters.len())
        .map(|index| format!("p{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let symbol = &binding.link_name;
    match operation {
        ClassOperation::Constructor(class) => {
            let outcome = format!("zcpp_outcome_{symbol}");
            Ok(format!(
                "struct {outcome} {{ int32_t error; void* value; }};\nextern \"C\" {outcome} {symbol}({}) noexcept {{ try {{ return {{0, new {class}({arguments})}}; }} catch (const std::bad_alloc&) {{ return {{1, nullptr}}; }} catch (const std::exception&) {{ return {{2, nullptr}}; }} catch (...) {{ return {{3, nullptr}}; }} }}\n",
                parameters.join(", ")
            ))
        }
        ClassOperation::Method { class, name } => {
            let result = cpp_type(&binding.function.result)?;
            let receiver = if binding.function.const_method {
                format!("const {class}*")
            } else {
                format!("{class}*")
            };
            let parameters = if binding.function.static_method {
                parameters.join(", ")
            } else {
                std::iter::once("void* self".to_owned())
                    .chain(parameters)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let call = if binding.function.static_method {
                format!("{class}::{name}({arguments})")
            } else {
                format!("static_cast<{receiver}>(self)->{name}({arguments})")
            };
            if binding.function.may_throw {
                let outcome = format!("zcpp_outcome_{symbol}");
                let value_field = if result == "void" {
                    String::new()
                } else {
                    format!(" {result} value;")
                };
                let success = if result == "void" {
                    format!("{call}; return {{0}};")
                } else {
                    format!("return {{0, {call}}};")
                };
                let failure = |code| {
                    if result == "void" {
                        format!("return {{{code}}};")
                    } else {
                        format!("return {{{code}, {{}}}};")
                    }
                };
                Ok(format!(
                    "struct {outcome} {{ int32_t error;{value_field} }};\nextern \"C\" {outcome} {symbol}({parameters}) noexcept {{ try {{ {success} }} catch (const std::bad_alloc&) {{ {} }} catch (const std::exception&) {{ {} }} catch (...) {{ {} }} }}\n",
                    failure(1),
                    failure(2),
                    failure(3)
                ))
            } else {
                let body = if result == "void" {
                    format!("{call};")
                } else {
                    format!("return {call};")
                };
                Ok(format!(
                    "extern \"C\" {result} {symbol}({parameters}) noexcept {{ {body} }}\n"
                ))
            }
        }
        ClassOperation::Release(class) => Ok(format!(
            "static_assert(std::is_nothrow_destructible_v<{class}>);\nextern \"C\" void {symbol}(void* self) noexcept {{ delete static_cast<{class}*>(self); }}\n"
        )),
        ClassOperation::FieldGet { class, name } => {
            let ty = cpp_type(&binding.function.result)?;
            Ok(format!(
                "extern \"C\" {ty} {symbol}(void* self) noexcept {{ return static_cast<const {class}*>(self)->{name}; }}\n"
            ))
        }
        ClassOperation::FieldSet { class, name } => {
            let ty = cpp_type(&binding.function.parameters[0])?;
            Ok(format!(
                "extern \"C\" void {symbol}(void* self, {ty} value) noexcept {{ static_cast<{class}*>(self)->{name} = value; }}\n"
            ))
        }
    }
}

fn cpp_type(value: &ValueType) -> Result<&'static str, String> {
    match value {
        ValueType::Void => Ok("void"),
        ValueType::Bool => Ok("bool"),
        ValueType::Signed(8) => Ok("int8_t"),
        ValueType::Signed(16) => Ok("int16_t"),
        ValueType::Signed(32) => Ok("int32_t"),
        ValueType::Signed(64) => Ok("int64_t"),
        ValueType::Unsigned(8) => Ok("uint8_t"),
        ValueType::Unsigned(16) => Ok("uint16_t"),
        ValueType::Unsigned(32) => Ok("uint32_t"),
        ValueType::Unsigned(64) => Ok("uint64_t"),
        ValueType::Float(32) => Ok("float"),
        ValueType::Float(64) => Ok("double"),
        _ => Err(format!("unsupported C++ scalar width: {value:?}")),
    }
}
