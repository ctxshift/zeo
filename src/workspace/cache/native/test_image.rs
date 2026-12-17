// A cached full harness may have a different path and dispatch index from an
// exact build. Its selected Zeo code cannot observe those details. Check that
// native startup and the C runtime operations in that code cannot observe them
// either. Only the system loader and libSystem may supply other code.
pub(super) fn is_plain_executable(bytes: &[u8]) -> bool {
    check_image(bytes).is_some()
}

fn check_image(bytes: &[u8]) -> Option<()> {
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const MH_EXECUTE: u32 = 2;
    const LC_SEGMENT_64: u32 = 0x19;
    const LC_SYMTAB: u32 = 0x2;
    const LC_LOAD_DYLIB: u32 = 0xc;
    const LC_LOAD_DYLINKER: u32 = 0xe;

    if word(bytes, 0)? != MH_MAGIC_64 || word(bytes, 12)? != MH_EXECUTE {
        return None;
    }
    let count = word(bytes, 16)?;
    let length = word(bytes, 20)? as usize;
    let mut commands = bytes.get(32..32 + length)?;
    let mut symbols = false;
    let mut loader = false;
    let mut libsystem = false;
    for _ in 0..count {
        let kind = word(commands, 0)?;
        let size = word(commands, 4)? as usize;
        if size < 8 {
            return None;
        }
        let (command, rest) = commands.split_at_checked(size)?;
        commands = rest;
        match kind {
            LC_SEGMENT_64 => {
                let sections = word(command, 64)? as usize;
                for section in command.get(72..72 + sections * 80)?.chunks_exact(80) {
                    // Regular data and code, literals, stubs and pointer tables.
                    // Initializers, interposing and unknown section types miss.
                    if !matches!(word(section, 64)? & 0xff, 0..=8 | 0xb | 0xc | 0xe)
                        || section.starts_with(b"__objc_")
                    {
                        return None;
                    }
                }
            }
            LC_SYMTAB if !symbols => {
                check_symbols(bytes, command)?;
                symbols = true;
            }
            LC_LOAD_DYLIB if !libsystem => {
                if name_at(command, word(command, 8)? as usize)? != b"/usr/lib/libSystem.B.dylib" {
                    return None;
                }
                libsystem = true;
            }
            LC_LOAD_DYLINKER if !loader => {
                if name_at(command, word(command, 8)? as usize)? != b"/usr/lib/dyld" {
                    return None;
                }
                loader = true;
            }
            // Other ordinary commands emitted by the system linker for this
            // executable. Unknown commands, including other library loads,
            // startup routines and dyld environment overrides, miss.
            0xb | 0x1b | 0x1d | 0x24 | 0x26 | 0x29 | 0x2a | 0x32 | 0x8000_0022 | 0x8000_0028
            | 0x8000_0033 | 0x8000_0034 => {}
            _ => return None,
        }
    }
    (commands.is_empty() && symbols && loader && libsystem).then_some(())
}

fn check_symbols(image: &[u8], command: &[u8]) -> Option<()> {
    let offset = word(command, 8)? as usize;
    let count = word(command, 12)? as usize;
    let start = word(command, 16)? as usize;
    let strings = image.get(start..start + word(command, 20)? as usize)?;
    for symbol in image.get(offset..offset + count * 16)?.chunks_exact(16) {
        if symbol[4] & 0xe0 != 0 || symbol[4] & 0x0e == 0 {
            continue;
        }
        let name = name_at(strings, word(symbol, 0)? as usize)?;
        // Reject definitions of the dispatcher's libc dependencies and of
        // helpers that C codegen or Clang can call for scalar and Result code.
        if matches!(
            name,
            b"_abort"
                | b"_exit"
                | b"_fflush"
                | b"_fprintf"
                | b"_fputc"
                | b"_fputs"
                | b"_fwrite"
                | b"_getenv"
                | b"_memcpy"
                | b"_memmove"
                | b"_memset"
                | b"_printf"
                | b"_putchar"
                | b"_puts"
                | b"_stderr"
                | b"_stdout"
                | b"_strlen"
                | b"_strtoul"
                | b"___stderrp"
                | b"___stdoutp"
                | b"___memcpy_chk"
                | b"___memmove_chk"
                | b"___memset_chk"
                | b"___stack_chk_fail"
                | b"___stack_chk_guard"
        ) {
            return None;
        }
    }
    Some(())
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn name_at(bytes: &[u8], offset: usize) -> Option<&[u8]> {
    let tail = bytes.get(offset..)?;
    tail.get(..tail.iter().position(|&byte| byte == 0)?)
}
