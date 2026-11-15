use super::{Binding, ClassOperation, ValueType};

pub fn adapter(binding: &Binding) -> Result<String, String> {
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
    let header = crate::analysis::lexical_key(&binding.header)
        .map_err(|error| error.to_string())?
        .display()
        .to_string()
        .replace('\\', "/");
    if header.contains('"') {
        return Err("C++ header path cannot contain a quote".into());
    }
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
            "#include <cstdint>\n#include <exception>\n#include <new>\n#include \"{header}\"\nstruct {outcome} {{ int32_t error;{value_field} }};\nextern \"C\" {outcome} {}({}) noexcept {{ try {{ {success} }} catch (const std::bad_alloc&) {{ {} }} catch (const std::exception&) {{ {} }} catch (...) {{ {} }} }}\n",
            binding.link_name,
            parameters.join(", "),
            failure(1),
            failure(2),
            failure(3)
        ));
    }
    Ok(format!(
        "#include <cstdint>\n#include \"{header}\"\nextern \"C\" {result} {}({}) noexcept {{ {body} }}\n",
        binding.link_name,
        parameters.join(", ")
    ))
}

fn class_adapter(binding: &Binding, operation: &ClassOperation) -> Result<String, String> {
    let header = crate::analysis::lexical_key(&binding.header)
        .map_err(|error| error.to_string())?
        .display()
        .to_string()
        .replace('\\', "/");
    if header.contains('"') {
        return Err("C++ header path cannot contain a quote".into());
    }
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
    let prelude = format!(
        "#include <cstdint>\n#include <exception>\n#include <new>\n#include <type_traits>\n#include \"{header}\"\n"
    );
    let symbol = &binding.link_name;
    match operation {
        ClassOperation::Constructor(class) => {
            let outcome = format!("zcpp_outcome_{symbol}");
            Ok(format!(
                "{prelude}struct {outcome} {{ int32_t error; void* value; }};\nextern \"C\" {outcome} {symbol}({}) noexcept {{ try {{ return {{0, new {class}({arguments})}}; }} catch (const std::bad_alloc&) {{ return {{1, nullptr}}; }} catch (const std::exception&) {{ return {{2, nullptr}}; }} catch (...) {{ return {{3, nullptr}}; }} }}\n",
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
                    "{prelude}struct {outcome} {{ int32_t error;{value_field} }};\nextern \"C\" {outcome} {symbol}({parameters}) noexcept {{ try {{ {success} }} catch (const std::bad_alloc&) {{ {} }} catch (const std::exception&) {{ {} }} catch (...) {{ {} }} }}\n",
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
                    "{prelude}extern \"C\" {result} {symbol}({parameters}) noexcept {{ {body} }}\n"
                ))
            }
        }
        ClassOperation::Release(class) => Ok(format!(
            "{prelude}static_assert(std::is_nothrow_destructible_v<{class}>);\nextern \"C\" void {symbol}(void* self) noexcept {{ delete static_cast<{class}*>(self); }}\n"
        )),
        ClassOperation::FieldGet { class, name } => {
            let ty = cpp_type(&binding.function.result)?;
            Ok(format!(
                "{prelude}extern \"C\" {ty} {symbol}(void* self) noexcept {{ return static_cast<const {class}*>(self)->{name}; }}\n"
            ))
        }
        ClassOperation::FieldSet { class, name } => {
            let ty = cpp_type(&binding.function.parameters[0])?;
            Ok(format!(
                "{prelude}extern \"C\" void {symbol}(void* self, {ty} value) noexcept {{ static_cast<{class}*>(self)->{name} = value; }}\n"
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
