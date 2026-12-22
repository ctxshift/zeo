"""Validate the executable envelope of a retained native rollback witness."""

import struct

from cutover_evidence import require


def check_native_image(path, host):
    data = path.read_bytes()
    try:
        if host.startswith("linux-"):
            valid = elf_image(data, 183 if host == "linux-arm64" else 62)
        elif host.startswith("windows-"):
            valid = pe_image(data, 0xaa64 if host == "windows-arm64" else 0x8664)
        else:
            valid = macho_image(data)
    except struct.error:
        valid = False
    require(valid, f"{host}: retained image is not a complete native executable")


def elf_image(data, machine):
    if data[:7] != b"\x7fELF\x02\x01\x01":
        return False
    kind, target, version, entry, phoff, _, _, ehsize, phsize, phnum = struct.unpack_from("<HHIQQQIHHH", data, 16)
    if entry == 0 or (machine == 183 and entry % 4):
        return False
    if not (kind in (2, 3) and target == machine and version == 1 and ehsize == 64
            and phsize == 56 and phnum > 0 and phoff >= ehsize and phoff + phsize * phnum <= len(data)):
        return False
    mapped_entry = False
    for i in range(phnum):
        kind, flags, offset, address, _, file_size, memory_size, _ = struct.unpack_from(
            "<IIQQQQQQ", data, phoff + i * phsize,
        )
        if kind != 1:
            continue
        if file_size > memory_size or offset + file_size > len(data):
            return False
        if flags & 1 and address <= entry < address + file_size:
            mapped_entry = True
    return mapped_entry


def pe_image(data, machine):
    if data[:2] != b"MZ":
        return False
    pe, = struct.unpack_from("<I", data, 60)
    if pe < 64 or data[pe:pe + 4] != b"PE\0\0":
        return False
    target, count, _, _, _, optional_size, flags = struct.unpack_from("<HHIIIHH", data, pe + 4)
    optional = pe + 24
    sections = optional + optional_size
    if not (target == machine and 0 < count <= 96 and flags & 2 and not flags & 0x2000
            and optional_size >= 112 and sections + count * 40 <= len(data)):
        return False
    magic, = struct.unpack_from("<H", data, optional)
    entry, = struct.unpack_from("<I", data, optional + 16)
    image_size, header_size = struct.unpack_from("<II", data, optional + 56)
    directories, = struct.unpack_from("<I", data, optional + 108)
    if machine == 0xaa64 and entry % 4:
        return False
    if not (magic == 0x20b and entry > 0 and sections + count * 40 <= header_size <= len(data)
            and 112 + directories * 8 <= optional_size):
        return False
    mapped_entry = False
    for i in range(count):
        section = sections + i * 40
        virtual_size, address, raw_size, raw_start = struct.unpack_from("<IIII", data, section + 8)
        attributes, = struct.unpack_from("<I", data, section + 36)
        if address + max(virtual_size, raw_size) > image_size:
            return False
        if raw_size and not (header_size <= raw_start and raw_start + raw_size <= len(data)):
            return False
        if attributes & 0x20000000 and address <= entry < address + raw_size:
            mapped_entry = True
    return mapped_entry


def macho_image(data):
    magic, cpu, _, kind, count, size, _, _ = struct.unpack_from("<8I", data)
    end = 32 + size
    if not (magic == 0xfeedfacf and cpu == 0x100000c and kind == 2 and 0 < count <= size // 8 and end <= len(data)):
        return False
    offset = 32
    entry = None
    executable_segments = []
    for _ in range(count):
        command, length = struct.unpack_from("<II", data, offset)
        if not (length >= 8 and length % 8 == 0 and offset + length <= end):
            return False
        if command == 0x19:  # LC_SEGMENT_64
            if length < 72:
                return False
            _, vm_size, file_start, file_size, _, protection, sections, _ = struct.unpack_from(
                "<4Q4I", data, offset + 24,
            )
            if 72 + sections * 80 != length or file_size > vm_size or file_start + file_size > len(data):
                return False
            if protection & 4:
                executable_segments.append((file_start, file_start + file_size))
        elif command == 0x80000028:  # LC_MAIN
            if length != 24 or entry is not None:
                return False
            entry, = struct.unpack_from("<Q", data, offset + 8)
        offset += length
    return offset == end and entry is not None and entry % 4 == 0 and entry >= end and any(
        start <= entry < stop for start, stop in executable_segments
    )
