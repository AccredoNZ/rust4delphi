import hashlib
import json
import struct
import sys
from pathlib import Path


def name_text(field, strings):
    if field[:1] == b"/":
        offset = int(field[1:].split(b"\0", 1)[0])
        if offset < 4 or offset >= len(strings):
            raise ValueError(f"invalid COFF section-name offset {offset}")
        end = strings.find(b"\0", offset)
        if end < 0:
            raise ValueError(f"unterminated COFF section name at {offset}")
        return strings[offset:end].decode("ascii")
    if field[:4] == b"\0\0\0\0":
        offset = struct.unpack_from("<I", field, 4)[0]
        if offset < 4 or offset >= len(strings):
            raise ValueError(f"invalid COFF symbol-name offset {offset}")
        end = strings.find(b"\0", offset)
        if end < 0:
            raise ValueError(f"unterminated COFF symbol at {offset}")
        return strings[offset:end].decode("ascii")
    return field.split(b"\0", 1)[0].decode("ascii")


def merge(data):
    if len(data) < 20:
        raise ValueError("truncated COFF header")
    machine, count, stamp, symbol_ptr, symbol_count, optional, flags = struct.unpack_from("<HHIIIHH", data)
    if machine != 0x014C or optional != 0:
        raise ValueError("merge_xdata.py accepts only i686 COFF objects")
    section_start = 20
    if count == 0 or section_start + count * 40 > len(data):
        raise ValueError("truncated COFF section table")
    if not symbol_ptr or symbol_ptr + symbol_count * 18 + 4 > len(data):
        raise ValueError("missing or truncated COFF symbol table")
    string_start = symbol_ptr + symbol_count * 18
    string_size = struct.unpack_from("<I", data, string_start)[0]
    if string_size < 4 or string_start + string_size != len(data):
        raise ValueError("invalid COFF string table")
    strings = data[string_start:]

    sections = []
    for index in range(count):
        header = list(struct.unpack_from("<8sIIIIIIHHI", data, section_start + index * 40))
        raw_start, raw_size, reloc_start, reloc_count = header[4], header[3], header[5], header[7]
        uninitialized = bool(header[9] & 0x00000080)
        if raw_size and not raw_start and not uninitialized:
            raise ValueError(f"raw pointer is zero for initialized section {index + 1}")
        if raw_size and raw_start and raw_start + raw_size > symbol_ptr:
            raise ValueError(f"invalid raw range for section {index + 1}")
        if uninitialized and (raw_start or reloc_count):
            raise ValueError(f"uninitialized section {index + 1} has raw bytes or relocations")
        if reloc_count and (not reloc_start or reloc_start + reloc_count * 10 > symbol_ptr):
            raise ValueError(f"invalid relocation range for section {index + 1}")
        raw = data[raw_start:raw_start + raw_size] if raw_size and raw_start else b""
        relocations = [struct.unpack_from("<IIH", data, reloc_start + j * 10) for j in range(reloc_count)] if reloc_count else []
        sections.append((header, raw, relocations))

    targets = {}
    for old_number, (header, _, _) in enumerate(sections, 1):
        if name_text(header[0], strings) == ".xdata":
            targets[old_number] = header
    if not targets:
        raise ValueError("object contains no .xdata sections")

    offsets = {}
    payload = bytearray()
    merged_relocations = []
    kept = []
    remap = {}
    max_alignment = 1
    for old_number, (header, raw, relocations) in enumerate(sections, 1):
        if old_number not in targets:
            remap[old_number] = len(kept) + 1
            kept.append((header, raw, relocations))
            continue
        align_bits = (header[9] >> 20) & 15
        alignment = 1 if not align_bits else 1 << (align_bits - 1)
        max_alignment = max(max_alignment, alignment)
        payload.extend(bytes((-len(payload)) % alignment))
        offsets[old_number] = len(payload)
        merged_relocations.extend((at + len(payload), symbol, kind) for at, symbol, kind in relocations)
        payload.extend(raw)
    if len(merged_relocations) > 0xFFFF:
        raise ValueError("merged xdata relocation count requires extended COFF relocations")
    new_number = len(kept) + 1
    if new_number > 0x7FFF:
        raise ValueError("merged section number exceeds COFF signed section field")

    symbols = bytearray(data[symbol_ptr:string_start])
    index = 0
    section_symbol_counts = {number: 0 for number in targets}
    while index < symbol_count:
        at = index * 18
        field, value, old_section, kind, storage, aux_count = struct.unpack_from("<8sIhHBB", symbols, at)
        if old_section in offsets:
            adjusted = value + offsets[old_section]
            if adjusted > 0xFFFFFFFF:
                raise ValueError(f"symbol value overflow at index {index}")
            struct.pack_into("<Ih", symbols, at + 8, adjusted, new_number)
            if storage == 3 and aux_count and name_text(field, strings) == ".xdata":
                section_symbol_counts[old_section] += 1
                aux = at + 18
                struct.pack_into("<IHHIhB3s", symbols, aux, len(payload), len(merged_relocations), 0, 0, 0, 0, b"\0\0\0")
        elif old_section > 0:
            if old_section not in remap:
                raise ValueError(f"symbol references invalid section {old_section}")
            struct.pack_into("<h", symbols, at + 12, remap[old_section])
            if storage == 3 and aux_count and name_text(field, strings) == name_text(sections[old_section - 1][0][0], strings):
                aux = at + 18
                associated = struct.unpack_from("<h", symbols, aux + 12)[0]
                if associated > 0:
                    if associated not in offsets and associated not in remap:
                        raise ValueError(f"associative section references invalid section {associated}")
                    struct.pack_into("<h", symbols, aux + 12, new_number if associated in offsets else remap[associated])
        index += 1 + aux_count
    if index != symbol_count or any(value != 1 for value in section_symbol_counts.values()):
        raise ValueError(f"expected one .xdata section symbol per contribution: {section_symbol_counts}")

    # A merged section has read-only initialized data flags and no COMDAT selection.
    alignment_bits = max_alignment.bit_length() << 20
    merged_header = [b".xdata\0\0", 0, 0, len(payload), 0, 0, 0, len(merged_relocations), 0, 0x40000040 | alignment_bits]
    kept.append((merged_header, bytes(payload), merged_relocations))

    out = bytearray(20 + len(kept) * 40)
    for index, (header, raw, relocations) in enumerate(kept):
        out.extend(bytes((-len(out)) % 4))
        is_uninitialized = bool(header[9] & 0x00000080)
        if not is_uninitialized:
            header[3] = len(raw)
        header[4] = len(out) if raw else 0
        out.extend(raw)
        header[5] = len(out) if relocations else 0
        header[7] = len(relocations)
        out.extend(b"".join(struct.pack("<IIH", *relocation) for relocation in relocations))
        struct.pack_into("<8sIIIIIIHHI", out, 20 + index * 40, *header)
    new_symbol_ptr = len(out)
    out.extend(symbols)
    out.extend(strings)
    struct.pack_into("<HHIIIHH", out, 0, machine, len(kept), stamp, new_symbol_ptr, symbol_count, optional, flags)
    return bytes(out), {
        "machine": f"0x{machine:04X}",
        "original_sections": count,
        "merged_xdata_sections": len(targets),
        "merged_section_number": new_number,
        "merged_xdata_bytes": len(payload),
        "merged_xdata_relocations": len(merged_relocations),
        "section_offsets": offsets,
    }


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: merge_xdata.py INPUT.obj OUTPUT.obj")
    source = Path(sys.argv[1]).resolve()
    destination = Path(sys.argv[2]).resolve()
    if source == destination:
        raise SystemExit("input and output must be different paths")
    original = source.read_bytes()
    rewritten, details = merge(original)
    destination.write_bytes(rewritten)
    details["input_sha256"] = hashlib.sha256(original).hexdigest()
    details["output_sha256"] = hashlib.sha256(rewritten).hexdigest()
    print(json.dumps(details, separators=(",", ":")))


if __name__ == "__main__":
    main()

