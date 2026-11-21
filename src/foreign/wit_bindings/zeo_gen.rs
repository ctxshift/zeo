use super::model::{
    BindingType, Function, Record, Resource, Shape, Variant, owned_resource_result, pascal,
    raw_record_name, raw_variant_name, record_exports_resource, record_owns_resource,
    variant_exports_resource, variant_owns_resource,
};
use crate::wit;
use std::fmt::Write as _;
use std::path::Path;

pub(super) fn write_if_changed(path: &Path, contents: &[u8]) -> Result<(), String> {
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    std::fs::write(path, contents).map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn materialize(resolved: &wit::Resolved, directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    for (index, (_, files)) in resolved.packages.iter().enumerate() {
        let destination = if index == 0 {
            directory.to_path_buf()
        } else {
            directory.join("deps").join(format!("dependency-{index}"))
        };
        std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
        for (source, contents) in files {
            let file = Path::new(source)
                .file_name()
                .ok_or_else(|| format!("WIT file {source:?} has no name"))?;
            write_if_changed(&destination.join(file), contents.as_bytes())?;
        }
    }
    Ok(())
}

pub(super) fn generated_source(
    records: &[Record],
    variants: &[Variant],
    resources: &[Resource],
    imports: &[Function],
    exports: &[Function],
) -> String {
    let mut source = String::from("// Generated from the selected WIT world. Do not edit.\n");
    let has_byte_stream = imports.iter().any(|function| {
        matches!(function.result.shape, Shape::ByteStream)
            || function
                .parameters
                .iter()
                .map(|ty| &ty.shape)
                .any(|shape| matches!(shape, Shape::ByteStream))
    });
    if imports.iter().chain(exports).any(|function| {
        function
            .parameters
            .iter()
            .map(|ty| &ty.shape)
            .chain([&function.result.shape])
            .any(|shape| matches!(shape, Shape::Map))
    }) {
        source.push_str("pub repr(C) struct WitMapU32U32Entry { pub key: u32, pub value: u32 }\n");
    }
    if !resources.is_empty()
        || imports.iter().any(|function| {
            function.asynchronous
                || matches!(
                    function.result.shape,
                    Shape::FutureU32 | Shape::FutureResultU32 | Shape::ByteStream
                )
                || function
                    .parameters
                    .iter()
                    .map(|ty| &ty.shape)
                    .any(|shape| matches!(shape, Shape::ByteStream))
        })
    {
        source.push_str("use intrinsic;\n");
    }
    if imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureU32))
    {
        source.push_str("pub resource struct WitFutureU32 { handle: u32 }\npub enum WitFutureError { Dropped, Cancelled }\nrepr(C) struct WitFutureOutcome { status: u32, value: u32 }\nconst FUTURE_COMPLETED: u32 = 0;\nconst FUTURE_DROPPED: u32 = 1;\nextern C fn zeo_wit_future_u32_drop(handle: u32) -> void;\nextern C fn zeo_wit_future_u32_start(handle: u32) -> RawPointer;\nextern C fn zeo_wit_future_u32_ready(call: RawPointer) -> bool;\nextern C fn zeo_wit_future_u32_release(call: RawPointer) -> WitFutureOutcome;\nfn future_start(handle: u32) -> RawPointer { unsafe { return zeo_wit_future_u32_start(handle); } }\nfn future_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_future_u32_ready(call); } }\nfn future_release(call: RawPointer) -> WitFutureOutcome { unsafe { return zeo_wit_future_u32_release(call); } }\npub fn future_u32_drop(value: WitFutureU32) -> void { const handle = value.handle; unsafe { intrinsic.ownership.assume_released(move value); zeo_wit_future_u32_drop(handle); } }\npub async fn future_u32_read(value: WitFutureU32) -> Result<u32, WitFutureError> { const handle = value.handle; unsafe { intrinsic.ownership.assume_released(move value); } const call = future_start(handle); while !future_ready(call) { await intrinsic.task.suspend(); } const outcome = future_release(call); if outcome.status == FUTURE_COMPLETED { return Result.Ok(outcome.value); } if outcome.status == FUTURE_DROPPED { return Result.Err(WitFutureError.Dropped); } return Result.Err(WitFutureError.Cancelled); }\n");
    }
    if imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureResultU32))
    {
        source.push_str(concat!(
            "pub resource struct WitFutureResultU32 { handle: u32 }\n",
            "pub enum WitFutureResultError { Dropped, Cancelled }\n",
            "repr(C) struct WitFutureResultOutcome { status: u32, is_err: bool, value: u32 }\n",
            "const FUTURE_RESULT_COMPLETED: u32 = 0;\nconst FUTURE_RESULT_DROPPED: u32 = 1;\n",
            "extern C fn zeo_wit_future_result_u32_drop(handle: u32) -> void;\n",
            "extern C fn zeo_wit_future_result_u32_start(handle: u32) -> RawPointer;\n",
            "extern C fn zeo_wit_future_result_u32_ready(call: RawPointer) -> bool;\n",
            "extern C fn zeo_wit_future_result_u32_release(call: RawPointer) -> WitFutureResultOutcome;\n",
            "fn future_result_start(handle: u32) -> RawPointer { unsafe { return zeo_wit_future_result_u32_start(handle); } }\n",
            "fn future_result_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_future_result_u32_ready(call); } }\n",
            "fn future_result_release(call: RawPointer) -> WitFutureResultOutcome { unsafe { return zeo_wit_future_result_u32_release(call); } }\n",
            "pub fn future_result_u32_drop(value: WitFutureResultU32) -> void { const handle = value.handle; unsafe { intrinsic.ownership.assume_released(move value); zeo_wit_future_result_u32_drop(handle); } }\n",
            "pub async fn future_result_u32_read(value: WitFutureResultU32) -> Result<Result<u32, u32>, WitFutureResultError> { const handle = value.handle; unsafe { intrinsic.ownership.assume_released(move value); } const call = future_result_start(handle); while !future_result_ready(call) { await intrinsic.task.suspend(); } const outcome = future_result_release(call); if outcome.status == FUTURE_RESULT_COMPLETED { if outcome.is_err { return Result.Ok(Result.Err(outcome.value)); } return Result.Ok(Result.Ok(outcome.value)); } if outcome.status == FUTURE_RESULT_DROPPED { return Result.Err(WitFutureResultError.Dropped); } return Result.Err(WitFutureResultError.Cancelled); }\n"
        ));
    }
    if has_byte_stream {
        source.push_str("pub resource struct WitByteStream { handle: u32 }\npub enum WitStreamError { Cancelled }\npub struct WitStreamRead { pub count: usize, pub eof: bool }\nrepr(C) struct WitStreamOutcome { status: u32, count: usize }\nconst STREAM_COMPLETED: u32 = 0;\nconst STREAM_DROPPED: u32 = 1;\nextern C fn zeo_wit_stream_u8_drop(handle: u32) -> void;\nextern C fn zeo_wit_stream_u8_start(handle: u32, output: RawPointer, capacity: usize) -> RawPointer;\nextern C fn zeo_wit_stream_u8_ready(call: RawPointer) -> bool;\nextern C fn zeo_wit_stream_u8_release(call: RawPointer) -> WitStreamOutcome;\nfn stream_start(handle: u32, output: &SliceMut) -> RawPointer { const capacity = intrinsic.mem.len(*output); unsafe { return zeo_wit_stream_u8_start(handle, intrinsic.mem.raw_slice_mut(output), capacity); } }\nfn stream_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_stream_u8_ready(call); } }\nfn stream_release(call: RawPointer) -> WitStreamOutcome { unsafe { return zeo_wit_stream_u8_release(call); } }\npub fn stream_u8_drop(value: WitByteStream) -> void { const handle = value.handle; unsafe { intrinsic.ownership.assume_released(move value); zeo_wit_stream_u8_drop(handle); } }\npub async fn stream_u8_read(value: &WitByteStream, output: SliceMut) -> Result<WitStreamRead, WitStreamError> { const call = stream_start((*value).handle, &output); while !stream_ready(call) { await intrinsic.task.suspend(); } const outcome = stream_release(call); _ = intrinsic.mem.len(output); if outcome.status == STREAM_COMPLETED { return Result.Ok(WitStreamRead { count: outcome.count, eof: false }); } if outcome.status == STREAM_DROPPED { return Result.Ok(WitStreamRead { count: outcome.count, eof: true }); } return Result.Err(WitStreamError.Cancelled); }\n");
    }
    if imports.iter().any(|function| {
        function
            .parameters
            .iter()
            .map(|ty| &ty.shape)
            .any(|shape| matches!(shape, Shape::ByteStream))
    }) {
        source.push_str(concat!(
            "pub resource struct WitByteStreamWriter { handle: u32, reader: u32, reader_taken: bool }\n",
            "pub enum WitStreamWriteError { Closed, Cancelled, ReaderTaken }\n",
            "repr(C) struct WitByteStreamHandles { reader: u32, writer: u32 }\n",
            "extern C fn zeo_wit_stream_u8_new() -> WitByteStreamHandles;\n",
            "extern C fn zeo_wit_stream_u8_drop_writer(handle: u32) -> void;\n",
            "extern C fn zeo_wit_stream_u8_write_start<'a>(handle: u32, input: Slice<'a>) -> RawPointer;\n",
            "extern C fn zeo_wit_stream_u8_write_ready(call: RawPointer) -> bool;\n",
            "extern C fn zeo_wit_stream_u8_write_release(call: RawPointer) -> WitStreamOutcome;\n",
            "fn stream_new() -> WitByteStreamHandles { unsafe { return zeo_wit_stream_u8_new(); } }\n",
            "fn stream_write_start<'a>(handle: u32, input: Slice<'a>) -> RawPointer { unsafe { return zeo_wit_stream_u8_write_start(handle, input); } }\n",
            "fn stream_write_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_stream_u8_write_ready(call); } }\n",
            "fn stream_write_release(call: RawPointer) -> WitStreamOutcome { unsafe { return zeo_wit_stream_u8_write_release(call); } }\n",
            "pub fn stream_u8_new() -> WitByteStreamWriter { const handles = stream_new(); return WitByteStreamWriter { handle: handles.writer, reader: handles.reader, reader_taken: false }; }\n",
            "pub fn stream_u8_take_reader(value: &mut WitByteStreamWriter) -> Result<WitByteStream, WitStreamWriteError> { if (*value).reader_taken { return Result.Err(WitStreamWriteError.ReaderTaken); } (*value).reader_taken = true; return Result.Ok(WitByteStream { handle: (*value).reader }); }\n",
            "pub fn stream_u8_drop_writer(value: WitByteStreamWriter) -> void { const handle = value.handle; const reader = value.reader; const reader_taken = value.reader_taken; unsafe { intrinsic.ownership.assume_released(move value); if !reader_taken { zeo_wit_stream_u8_drop(reader); } zeo_wit_stream_u8_drop_writer(handle); } }\n",
            "pub async fn stream_u8_write<'a>(value: &WitByteStreamWriter, input: Slice<'a>) -> Result<usize, WitStreamWriteError> { const call = stream_write_start((*value).handle, input); while !stream_write_ready(call) { await intrinsic.task.suspend(); } const outcome = stream_write_release(call); _ = intrinsic.mem.len(input); if outcome.status == STREAM_COMPLETED { return Result.Ok(outcome.count); } if outcome.status == STREAM_DROPPED { return Result.Err(WitStreamWriteError.Closed); } return Result.Err(WitStreamWriteError.Cancelled); }\n"
        ));
    }
    for record in records {
        if record_exports_resource(record, resources) {
            continue;
        }
        let owns_resource = record_owns_resource(record, resources);
        let _ = write!(
            source,
            "pub {}struct {} {{ ",
            if owns_resource { "" } else { "repr(C) " },
            record.name
        );
        for (name, ty) in &record.fields {
            let _ = write!(source, "pub {name}: {ty}, ");
        }
        source.push_str("}\n");
        if owns_resource {
            let _ = write!(source, "repr(C) struct {} {{ ", raw_record_name(record));
            for (name, ty) in &record.fields {
                let _ = write!(
                    source,
                    "{name}: {}, ",
                    if resources.iter().any(|resource| resource.name == *ty) {
                        "i32"
                    } else {
                        ty
                    }
                );
            }
            source.push_str("}\n");
        }
    }
    for variant in variants {
        if variant_exports_resource(variant, resources) {
            continue;
        }
        let _ = write!(source, "pub enum {} {{ ", variant.name);
        for (name, payload) in &variant.cases {
            source.push_str(&pascal(name).unwrap());
            if let Some(ty) = payload {
                let _ = write!(source, "({ty})");
            }
            source.push_str(", ");
        }
        source.push_str("}\n");
        if variant_owns_resource(variant, resources) {
            let _ = write!(source, "enum {} {{ ", raw_variant_name(variant));
            for (name, payload) in &variant.cases {
                source.push_str(&pascal(name).unwrap());
                if let Some(ty) = payload {
                    let _ = write!(
                        source,
                        "({}), ",
                        if resources.iter().any(|resource| resource.name == *ty) {
                            "i32"
                        } else {
                            ty
                        }
                    );
                } else {
                    source.push_str(", ");
                }
            }
            source.push_str("}\n");
        }
    }
    for resource in resources {
        if resource.exported {
            continue;
        }
        let _ = writeln!(
            source,
            "pub resource struct {} {{ handle: i32 }}",
            resource.name
        );
        let _ = writeln!(
            source,
            "extern C fn {}_zeo_drop(handle: i32) -> void;",
            resource.drop_c
        );
        let _ = write!(
            source,
            "pub fn {}(value: {}) -> void {{\n    const handle = value.handle;\n    unsafe {{ intrinsic.ownership.assume_released(move value); }}\n    unsafe {{ {}_zeo_drop(handle); }}\n}}\n",
            resource.drop_zeo, resource.name, resource.drop_c
        );
    }
    if imports.iter().any(|function| {
        function.asynchronous
            && resources.iter().any(|resource| {
                !resource.exported
                    && function.result.shape.resource() == Some((resource.wit_id, false))
            })
    }) {
        source.push_str("pub enum WitAsyncError { Cancelled }\nrepr(C) struct WitAsyncResourceOutcome { status: u32, handle: i32 }\n");
    }
    for function in imports {
        let parameters = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("p{index}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        if function.asynchronous {
            let raw_parameters = function
                .parameters
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    format!(
                        "p{index}: {}",
                        if resources.iter().any(|resource| !resource.exported
                            && ty.shape.resource() == Some((resource.wit_id, false)))
                        {
                            "i32"
                        } else {
                            &ty.name
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let owned_parameter = |ty: &BindingType| {
                resources.iter().any(|resource| {
                    !resource.exported && ty.shape.resource() == Some((resource.wit_id, false))
                })
            };
            let mut moved = String::new();
            for (index, ty) in function.parameters.iter().enumerate() {
                if owned_parameter(ty) {
                    let _ = write!(
                        moved,
                        "const h{index} = p{index}.handle; intrinsic.ownership.assume_released(move p{index}); "
                    );
                }
            }
            let arguments = function
                .parameters
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    if owned_parameter(ty) {
                        format!("h{index}")
                    } else {
                        format!("p{index}")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let owned_result = owned_parameter(&function.result);
            let _ = write!(
                source,
                "extern C fn {}({raw_parameters}) -> RawPointer;\nextern C fn {}_ready(call: RawPointer) -> bool;\nextern C fn {}_release(call: RawPointer) -> {};\n",
                function.c_name,
                function.c_name,
                function.c_name,
                if owned_result {
                    "WitAsyncResourceOutcome"
                } else {
                    &function.result.name
                }
            );
            let release = if matches!(function.result.shape, Shape::Void) {
                format!("{}_release(call); return;", function.c_name)
            } else if owned_result {
                format!(
                    "const outcome = {}_release(call); if outcome.status != 0 {{ return Result.Err(WitAsyncError.Cancelled); }} return Result.Ok({} {{ handle: outcome.handle }});",
                    function.c_name, function.result
                )
            } else {
                format!("return {}_release(call);", function.c_name)
            };
            let _ = write!(
                source,
                "pub async fn {}({parameters}) -> {} {{\n  unsafe {{ {moved}const call = {}({arguments}); while !{}_ready(call) {{ await intrinsic.task.suspend(); }} {release} }}\n}}\n",
                function.zeo_name,
                if owned_result {
                    format!("Result<{}, WitAsyncError>", function.result)
                } else {
                    function.result.name.clone()
                },
                function.c_name,
                function.c_name
            );
            continue;
        }
        let raw_parameters = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                let raw = if matches!(ty.shape, Shape::ByteStream) {
                    return format!("p{index}: u32");
                } else if let Some((_, raw)) = owned_resource_result(resources, ty) {
                    return format!("p{index}: {raw}");
                } else if let Some(record) = records.iter().find(|record| {
                    ty.shape.record() == Some(record.wit_id)
                        && record_owns_resource(record, resources)
                }) {
                    return format!("p{index}: {}", raw_record_name(record));
                } else if let Some(variant) = variants.iter().find(|variant| {
                    ty.shape.variant() == Some(variant.wit_id)
                        && variant_owns_resource(variant, resources)
                }) {
                    return format!("p{index}: {}", raw_variant_name(variant));
                } else if ty.shape.resource().is_some() {
                    "i32"
                } else {
                    &ty.name
                };
                format!("p{index}: {raw}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let lifetime = if function
            .parameters
            .iter()
            .any(|ty| matches!(ty.shape, Shape::Bytes { .. }))
        {
            "<'a>"
        } else {
            ""
        };
        let _ = writeln!(
            source,
            "extern C fn {}{lifetime}({raw_parameters}) -> {};",
            function.c_name,
            if let Some((_, raw)) = owned_resource_result(resources, &function.result) {
                raw
            } else if matches!(
                function.result.shape,
                Shape::FutureU32 | Shape::FutureResultU32 | Shape::ByteStream
            ) {
                "u32".to_owned()
            } else if resources
                .iter()
                .any(|resource| function.result.shape.resource() == Some((resource.wit_id, false)))
            {
                "i32".to_owned()
            } else if let Some(variant) = variants.iter().find(|variant| {
                function.result.shape.variant() == Some(variant.wit_id)
                    && variant_owns_resource(variant, resources)
            }) {
                raw_variant_name(variant)
            } else {
                function.result.name.clone()
            }
        );
        let _ = write!(
            source,
            "pub fn {}{lifetime}({parameters}) -> {} {{\n    unsafe {{ ",
            function.zeo_name, function.result
        );
        for (index, ty) in function.parameters.iter().enumerate() {
            if matches!(ty.shape, Shape::ByteStream)
                || ty.shape.resource().is_some_and(|(_, borrowed)| !borrowed)
            {
                let _ = write!(
                    source,
                    "const raw{index} = p{index}.handle; intrinsic.ownership.assume_released(move p{index}); "
                );
            } else if let Some((_, raw)) = owned_resource_result(resources, ty) {
                let _ = write!(
                    source,
                    "var raw{index}: {raw}; match move p{index} {{ Result.Ok(value) => {{ const handle = value.handle; intrinsic.ownership.assume_released(move value); raw{index} = Result.Ok(handle); }} Result.Err(error) => {{ raw{index} = Result.Err(error); }} }} "
                );
            } else if let Some(record) = records.iter().find(|record| {
                ty.shape.record() == Some(record.wit_id) && record_owns_resource(record, resources)
            }) {
                let _ = write!(source, "const raw{index} = {} {{ ", raw_record_name(record));
                for (field, nested) in &record.fields {
                    let _ = write!(
                        source,
                        "{field}: p{index}.{field}{}, ",
                        if resources.iter().any(|resource| resource.name == *nested) {
                            ".handle"
                        } else {
                            ""
                        }
                    );
                }
                let _ = write!(
                    source,
                    "}}; intrinsic.ownership.assume_released(move p{index}); "
                );
            } else if let Some(variant) = variants.iter().find(|variant| {
                ty.shape.variant() == Some(variant.wit_id)
                    && variant_owns_resource(variant, resources)
            }) {
                let _ = write!(
                    source,
                    "var raw{index}: {}; match move p{index} {{ ",
                    raw_variant_name(variant)
                );
                for (case_name, payload) in &variant.cases {
                    let case = pascal(case_name).unwrap();
                    if let Some(payload) = payload {
                        if resources.iter().any(|resource| resource.name == *payload) {
                            let _ = write!(
                                source,
                                "{}.{case}(value) => {{ const handle = value.handle; intrinsic.ownership.assume_released(move value); raw{index} = {}.{case}(handle); }} ",
                                variant.name,
                                raw_variant_name(variant)
                            );
                        } else {
                            let _ = write!(
                                source,
                                "{}.{case}(value) => {{ raw{index} = {}.{case}(value); }} ",
                                variant.name,
                                raw_variant_name(variant)
                            );
                        }
                    } else {
                        let _ = write!(
                            source,
                            "{}.{case} => {{ raw{index} = {}.{case}; }} ",
                            variant.name,
                            raw_variant_name(variant)
                        );
                    }
                }
                source.push_str("} ");
            }
        }
        let arguments = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                if matches!(ty.shape, Shape::ByteStream)
                    || ty.shape.resource().is_some_and(|(_, borrowed)| !borrowed)
                    || owned_resource_result(resources, ty).is_some()
                {
                    format!("raw{index}")
                } else if ty.shape.resource().is_some_and(|(_, borrowed)| borrowed) {
                    format!("(*p{index}).handle")
                } else if records.iter().any(|record| {
                    ty.shape.record() == Some(record.wit_id)
                        && record_owns_resource(record, resources)
                }) || variants.iter().any(|variant| {
                    ty.shape.variant() == Some(variant.wit_id)
                        && variant_owns_resource(variant, resources)
                }) {
                    format!("raw{index}")
                } else if ty.shape.list_element().is_some() {
                    format!("move p{index}")
                } else {
                    format!("p{index}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        if matches!(function.result.shape, Shape::FutureU32) {
            let _ = write!(
                source,
                "return WitFutureU32 {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.c_name
            );
            continue;
        }
        if matches!(function.result.shape, Shape::FutureResultU32) {
            let _ = write!(
                source,
                "return WitFutureResultU32 {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.c_name
            );
            continue;
        }
        if matches!(function.result.shape, Shape::ByteStream) {
            let _ = write!(
                source,
                "return WitByteStream {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.c_name
            );
            continue;
        }
        if resources
            .iter()
            .any(|resource| function.result.shape.resource() == Some((resource.wit_id, false)))
        {
            let _ = write!(
                source,
                "return {} {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.result, function.c_name
            );
            continue;
        }
        if let Some((resource, _)) = owned_resource_result(resources, &function.result) {
            let _ = write!(
                source,
                "const raw = {}({arguments}); match raw {{ Result.Ok(handle) => {{ return Result.Ok({} {{ handle: handle }}); }} Result.Err(error) => {{ return Result.Err(error); }} }} }}\n}}\n",
                function.c_name, resource.name
            );
            continue;
        }
        if let Some(variant) = variants.iter().find(|variant| {
            function.result.shape.variant() == Some(variant.wit_id)
                && variant_owns_resource(variant, resources)
        }) {
            let _ = write!(
                source,
                "const raw = {}({arguments}); match move raw {{ ",
                function.c_name
            );
            for (case_name, payload) in &variant.cases {
                let case = pascal(case_name).unwrap();
                if let Some(payload) = payload {
                    if resources.iter().any(|resource| resource.name == *payload) {
                        let _ = write!(
                            source,
                            "{}.{case}(handle) => {{ return {}.{case}({payload} {{ handle: handle }}); }} ",
                            raw_variant_name(variant),
                            variant.name
                        );
                    } else {
                        let _ = write!(
                            source,
                            "{}.{case}(value) => {{ return {}.{case}(value); }} ",
                            raw_variant_name(variant),
                            variant.name
                        );
                    }
                } else {
                    let _ = write!(
                        source,
                        "{}.{case} => {{ return {}.{case}; }} ",
                        raw_variant_name(variant),
                        variant.name
                    );
                }
            }
            source.push_str("} }\n}\n");
            continue;
        }
        if !matches!(function.result.shape, Shape::Void) {
            source.push_str("return ");
        }
        let _ = writeln!(source, "{}({arguments}); }}", function.c_name);
        if matches!(function.result.shape, Shape::Void) {
            source.push_str("    return;\n");
        }
        source.push_str("}\n");
    }
    source
}
