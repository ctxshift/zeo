use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::host_os::{Kind, Operation as Op};
use std::collections::BTreeSet;

impl Checker<'_> {
    pub(super) fn host_os_operation(
        &mut self,
        namespace: &str,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if self.project.settings.platform.is_wasm() {
            return Err(Diagnostic::new(
                token.offset,
                format!("intrinsic.{namespace} is not supported on WASM targets"),
            ));
        }
        let (op, arity) = match (namespace, name) {
            ("env", "arg_count") => (Op::EnvArgCount, 0),
            ("env", "arg_at") => (Op::EnvArgAt, 2),
            ("env", "var") => (Op::EnvVar, 2),
            ("io", "stdout_write") => (Op::IoStdoutWrite, 1),
            ("io", "stderr_write") => (Op::IoStderrWrite, 1),
            ("io", "stdin_read") => (Op::IoStdinRead, 1),
            ("fs", "open_read") => (Op::FsOpenRead, 1),
            ("fs", "open_write") => (Op::FsOpenWrite, 1),
            ("fs", "read") => (Op::FsRead, 2),
            ("fs", "write") => (Op::FsWrite, 2),
            ("fs", "size") => (Op::FsSize, 1),
            ("fs", "exists") => (Op::FsExists, 1),
            ("fs", "is_dir") => (Op::FsIsDir, 1),
            ("fs", "is_file") => (Op::FsIsFile, 1),
            ("fs", "stat_size") => (Op::FsStatSize, 1),
            ("fs", "read_dir") => (Op::FsReadDir, 2),
            ("fs", "close") => (Op::FsClose, 1),
            ("fs", "mmap_read") => (Op::FsMmapRead, 1),
            ("fs", "mapped_slice") => (Op::FsMappedSlice, 1),
            ("fs", "mapped_len") => (Op::FsMappedLen, 1),
            ("fs", "unmap") => (Op::FsUnmap, 1),
            ("os", "cpu_count") => (Op::OsCpuCount, 0),
            ("os", "current_exe") => (Op::OsCurrentExe, 1),
            ("os", "dlopen") => (Op::OsDlopen, 1),
            ("os", "dlsym") => (Op::OsDlsym, 2),
            ("os", "dlclose") => (Op::OsDlclose, 1),
            ("os", "random_bytes") => (Op::OsRandomBytes, 1),
            ("time", "monotonic_ns") => (Op::TimeMonotonicNs, 0),
            ("time", "sleep_ms") => (Op::TimeSleepMs, 1),
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    format!("unknown intrinsic.{namespace} operation '{name}'"),
                ));
            }
        };
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                format!("wrong intrinsic.{namespace}.{name} argument count"),
            ));
        }
        let usize_ty = Type::parse(
            &Token {
                text: "usize".into(),
                ..token.clone()
            },
            self.project.settings.pointer_bits,
        )?;
        let u64_ty = Type::parse(
            &Token {
                text: "u64".into(),
                ..token.clone()
            },
            self.project.settings.pointer_bits,
        )?;
        let text_ty = self.types.memory(crate::memory::Kind::Text);
        let slice_ty = self.types.memory(crate::memory::Kind::Slice);
        let slice_mut_ty = self.types.memory(crate::memory::Kind::SliceMut);
        let raw_ptr_ty = self.types.memory(crate::memory::Kind::RawPointer);
        let require_host_ref =
            |checker: &Self, ty: Type, expected: Kind, want_mut: bool, msg: &str, offset: usize| {
                if !checker
                    .types
                    .reference_parts(ty)
                    .is_some_and(|(inner, mutable)| {
                        mutable == want_mut && checker.types.host_os_kind(inner) == Some(expected)
                    })
                {
                    return Err(Diagnostic::new(offset, msg));
                }
                Ok(())
            };

        match op {
            Op::EnvArgCount | Op::OsCpuCount => Ok(Expression {
                source_offset: None,
                ty: usize_ty,
                kind: ExpressionKind::HostOs(op, vec![]),
            }),
            Op::EnvArgAt => {
                let index = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(index.ty, usize_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.optional(usize_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![index, buf]),
                })
            }
            Op::EnvVar => {
                let var_name = self.expression_with(&args[0], Some(text_ty))?;
                self.require(var_name.ty, text_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.optional(usize_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![var_name, buf]),
                })
            }
            Op::IoStdoutWrite | Op::IoStderrWrite => {
                let data = self.expression_with(&args[0], Some(slice_ty))?;
                self.require(data.ty, slice_ty, args[0].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(usize_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![data]),
                })
            }
            Op::IoStdinRead | Op::OsCurrentExe => {
                let buf = self.expression_with(&args[0], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[0].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(usize_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![buf]),
                })
            }
            Op::FsOpenRead | Op::FsOpenWrite => {
                let path = self.expression_with(&args[0], Some(text_ty))?;
                self.require(path.ty, text_ty, args[0].span())?;
                let file_ty = self.types.host_os(Kind::File);
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(file_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![path]),
                })
            }
            Op::FsMmapRead => {
                let path = self.expression_with(&args[0], Some(text_ty))?;
                self.require(path.ty, text_ty, args[0].span())?;
                let mapped_ty = self.types.host_os(Kind::MappedFile);
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(mapped_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![path]),
                })
            }
            Op::FsMappedSlice => {
                let mapped = self.expression(&args[0])?;
                require_host_ref(
                    self,
                    mapped.ty,
                    Kind::MappedFile,
                    false,
                    "intrinsic.fs.mapped_slice requires a shared reference to a MappedFile",
                    args[0].span().start,
                )?;
                let mut src = self
                    .reference_origin(&mapped)
                    .unwrap_or_else(|| self.new_loan(Vec::new(), false, BTreeSet::default()));
                for origin in &mut src.origins {
                    origin.opaque = true;
                }
                let loan = self.combine_loans(vec![src], false);
                let expr = Expression {
                    source_offset: None,
                    ty: slice_ty,
                    kind: ExpressionKind::HostOs(op, vec![mapped]),
                };
                Ok(self.attach_loan(expr, loan))
            }
            Op::FsMappedLen => {
                let mapped = self.expression(&args[0])?;
                require_host_ref(
                    self,
                    mapped.ty,
                    Kind::MappedFile,
                    false,
                    "intrinsic.fs.mapped_len requires a shared reference to a MappedFile",
                    args[0].span().start,
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: usize_ty,
                    kind: ExpressionKind::HostOs(op, vec![mapped]),
                })
            }
            Op::FsRead => {
                let file = self.expression(&args[0])?;
                require_host_ref(
                    self,
                    file.ty,
                    Kind::File,
                    true,
                    "intrinsic.fs.read requires a mutable reference to a File",
                    args[0].span().start,
                )?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(usize_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![file, buf]),
                })
            }
            Op::FsWrite => {
                let file = self.expression(&args[0])?;
                require_host_ref(
                    self,
                    file.ty,
                    Kind::File,
                    true,
                    "intrinsic.fs.write requires a mutable reference to a File",
                    args[0].span().start,
                )?;
                let data = self.expression_with(&args[1], Some(slice_ty))?;
                self.require(data.ty, slice_ty, args[1].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(usize_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![file, data]),
                })
            }
            Op::FsSize => {
                let file = self.expression(&args[0])?;
                require_host_ref(
                    self,
                    file.ty,
                    Kind::File,
                    false,
                    "intrinsic.fs.size requires a shared reference to a File",
                    args[0].span().start,
                )?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(u64_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![file]),
                })
            }
            Op::FsExists | Op::FsIsDir | Op::FsIsFile => {
                let path = self.expression_with(&args[0], Some(text_ty))?;
                self.require(path.ty, text_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Bool,
                    kind: ExpressionKind::HostOs(op, vec![path]),
                })
            }
            Op::FsStatSize => {
                let path = self.expression_with(&args[0], Some(text_ty))?;
                self.require(path.ty, text_ty, args[0].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(u64_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![path]),
                })
            }
            Op::FsReadDir => {
                let path = self.expression_with(&args[0], Some(text_ty))?;
                self.require(path.ty, text_ty, args[0].span())?;
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(usize_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![path, buf]),
                })
            }
            Op::OsRandomBytes => {
                let buf = self.expression_with(&args[0], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[0].span())?;
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(Type::Void, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![buf]),
                })
            }
            Op::OsDlopen => {
                if self.unsafe_depth == 0 {
                    return Err(Diagnostic::new(
                        token.offset,
                        "intrinsic.os.dlopen requires an unsafe block",
                    ));
                }
                let path = self.expression_with(&args[0], Some(text_ty))?;
                self.require(path.ty, text_ty, args[0].span())?;
                let lib_ty = self.types.host_os(Kind::DynLib);
                let err_ty = self.types.io_error();
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.result(lib_ty, err_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![path]),
                })
            }
            Op::OsDlsym => {
                if self.unsafe_depth == 0 {
                    return Err(Diagnostic::new(
                        token.offset,
                        "intrinsic.os.dlsym requires an unsafe block",
                    ));
                }
                let lib = self.expression(&args[0])?;
                require_host_ref(
                    self,
                    lib.ty,
                    Kind::DynLib,
                    false,
                    "intrinsic.os.dlsym requires a shared reference to a DynLib",
                    args[0].span().start,
                )?;
                let symbol = self.expression_with(&args[1], Some(text_ty))?;
                self.require(symbol.ty, text_ty, args[1].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.optional(raw_ptr_ty, token)?,
                    kind: ExpressionKind::HostOs(op, vec![lib, symbol]),
                })
            }
            Op::FsClose | Op::FsUnmap | Op::OsDlclose => {
                let kind = match op {
                    Op::FsClose => Kind::File,
                    Op::FsUnmap => Kind::MappedFile,
                    Op::OsDlclose => Kind::DynLib,
                    _ => unreachable!(),
                };
                let target_ty = self.types.host_os(kind);
                let target = self.expression_with(&args[0], Some(target_ty))?;
                self.require(target.ty, target_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::HostOs(op, vec![target]),
                })
            }
            Op::TimeMonotonicNs => Ok(Expression {
                source_offset: None,
                ty: u64_ty,
                kind: ExpressionKind::HostOs(op, vec![]),
            }),
            Op::TimeSleepMs => {
                let ms = self.expression_with(&args[0], Some(u64_ty))?;
                self.require(ms.ty, u64_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::HostOs(op, vec![ms]),
                })
            }
        }
    }
}
