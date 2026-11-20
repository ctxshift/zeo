use super::{Emitter, Expression, Type};
use crate::host_os::Operation as Op;

impl Emitter<'_> {
    pub(super) fn host_os_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        match op {
            Op::EnvArgCount => self.temporary(ty, "zeo_env_arg_count()"),
            Op::OsCpuCount => self.temporary(ty, "zeo_os_cpu_count()"),
            Op::EnvArgAt => {
                let result = self.temporary(ty, "{0}");
                let len = self.temporary_c("uintptr_t", "0");
                self.line(&format!(
                    "if (zeo_env_arg_at({}, {}, &{len})) {{ {result}.tag = 1; {result}.payload.v1.f0 = {len}; }} else {{ {result}.tag = 0; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::EnvVar => {
                let result = self.temporary(ty, "{0}");
                let len = self.temporary_c("uintptr_t", "0");
                self.line(&format!(
                    "if (zeo_env_var({}, {}, &{len})) {{ {result}.tag = 1; {result}.payload.v1.f0 = {len}; }} else {{ {result}.tag = 0; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::IoStdoutWrite | Op::IoStderrWrite => {
                let helper = match op {
                    Op::IoStdoutWrite => "zeo_io_stdout_write",
                    Op::IoStderrWrite => "zeo_io_stderr_write",
                    _ => unreachable!(),
                };
                let result = self.temporary(ty, "{0}");
                let count = self.temporary_c("uintptr_t", "0");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if ({helper}({}, &{count}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {count}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::IoStdinRead | Op::OsCurrentExe => {
                let helper = match op {
                    Op::IoStdinRead => "zeo_io_stdin_read",
                    Op::OsCurrentExe => "zeo_os_current_exe",
                    _ => unreachable!(),
                };
                let result = self.temporary(ty, "{0}");
                let count = self.temporary_c("uintptr_t", "0");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if ({helper}({}, &{count}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {count}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::FsOpenRead | Op::FsOpenWrite => {
                let helper = match op {
                    Op::FsOpenRead => "zeo_fs_open_read",
                    Op::FsOpenWrite => "zeo_fs_open_write",
                    _ => unreachable!(),
                };
                let result = self.temporary(ty, "{0}");
                let file = self.temporary_c("zeo_file", "{0}");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if ({helper}({}, &{file}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {file}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::FsMmapRead => {
                let result = self.temporary(ty, "{0}");
                let mapped = self.temporary_c("zeo_mapped_file", "{0}");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if (zeo_fs_mmap_read({}, &{mapped}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {mapped}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::FsMappedSlice => self.temporary(ty, &format!("zeo_fs_mapped_slice({})", values[0])),
            Op::FsMappedLen => self.temporary(ty, &format!("zeo_fs_mapped_len({})", values[0])),
            Op::FsUnmap => {
                self.line(&format!("zeo_fs_unmap({});", values[0]));
                String::new()
            }
            Op::OsDlopen => {
                let result = self.temporary(ty, "{0}");
                let lib = self.temporary_c("zeo_dynlib", "{0}");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if (zeo_os_dlopen({}, &{lib}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {lib}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::OsDlsym => {
                let result = self.temporary(ty, "{0}");
                let ptr = self.temporary_c("uint8_t *", "NULL");
                self.line(&format!(
                    "if (zeo_os_dlsym({}, {}, &{ptr})) {{ {result}.tag = 1; {result}.payload.v1.f0 = {ptr}; }} else {{ {result}.tag = 0; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::OsDlclose => {
                self.line(&format!("zeo_os_dlclose({});", values[0]));
                String::new()
            }
            Op::FsRead | Op::FsWrite => {
                let helper = match op {
                    Op::FsRead => "zeo_fs_read",
                    Op::FsWrite => "zeo_fs_write",
                    _ => unreachable!(),
                };
                let result = self.temporary(ty, "{0}");
                let count = self.temporary_c("uintptr_t", "0");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if ({helper}({}, {}, &{count}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {count}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::FsSize => {
                let result = self.temporary(ty, "{0}");
                let size = self.temporary_c("uint64_t", "0");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if (zeo_fs_size({}, &{size}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {size}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::FsExists => self.temporary(ty, &format!("zeo_fs_exists({})", values[0])),
            Op::FsIsDir => self.temporary(ty, &format!("zeo_fs_is_dir({})", values[0])),
            Op::FsIsFile => self.temporary(ty, &format!("zeo_fs_is_file({})", values[0])),
            Op::FsStatSize => {
                let result = self.temporary(ty, "{0}");
                let size = self.temporary_c("uint64_t", "0");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if (zeo_fs_stat_size({}, &{size}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {size}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::FsReadDir => {
                let result = self.temporary(ty, "{0}");
                let count = self.temporary_c("uintptr_t", "0");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if (zeo_fs_read_dir({}, {}, &{count}, &{err})) {{ {result}.tag = 0; {result}.payload.v0.f0 = {count}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::FsClose => {
                self.line(&format!("zeo_fs_close({});", values[0]));
                String::new()
            }
            Op::OsRandomBytes => {
                let result = self.temporary(ty, "{0}");
                let err = self.temporary_c("uint32_t", "0");
                self.line(&format!(
                    "if (zeo_os_random_bytes({}, &{err})) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {err}; }}",
                    values[0]
                ));
                result
            }
            Op::TimeMonotonicNs => self.temporary(ty, "zeo_time_monotonic_ns()"),
            Op::TimeSleepMs => {
                self.line(&format!("zeo_time_sleep_ms({});", values[0]));
                String::new()
            }
        }
    }
}
