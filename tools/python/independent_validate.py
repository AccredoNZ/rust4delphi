"""Independently validate Rust Win64 unwind metadata in a Delphi-linked PE.

Usage: python independent_validate.py rust-original.obj merged.exe host.map [mapped-anchor.exe [direct-map declarations.inc]]
       python independent_validate.py --corrupt-demo rust-original.obj merged.exe host.map [mapped-anchor.exe [direct-map declarations.inc]]
"""
import hashlib
import re
from collections import Counter
import shutil
import struct
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path


def u(fmt, data, off=0):
    return struct.unpack_from(fmt, data, off)


def section_number(raw):
    if raw in (0xFFFF, 0xFFFE):
        return raw - 0x10000
    return raw


def relocation_table(obj, sec):
    if sec.chars & 0x01000000:
        assert sec.nrel == 0xFFFF, 'invalid COFF relocation-overflow header'
        count = u('<I', obj, sec.rel)[0]
        assert count > 0, 'invalid COFF relocation-overflow record'
        return sec.rel + 10, count - 1
    return sec.rel, sec.nrel


@dataclass
class Section:
    name: bytes; size: int; raw: int; rel: int; nrel: int; chars: int; rva: int = 0


def coff(path):
    b = path.read_bytes()
    machine, count, _, symptr, nsym, optional, _ = u('<HHIIIHH', b)
    assert machine == 0x8664 and optional == 0, 'expected x64 COFF object'
    strings = b[symptr + nsym * 18:]
    def section_name(raw):
        raw = raw.rstrip(b'\0')
        if raw.startswith(b'/') and raw[1:].isdigit():
            start = int(raw[1:]); end = strings.find(b'\0', start)
            return strings[start:end]
        return raw
    sections = []
    for i in range(count):
        h = u('<8sIIIIIIHHI', b, 20 + 40 * i)
        sections.append(Section(section_name(h[0]), h[3], h[4], h[5], h[7], h[9]))
    def symbol_name(raw):
        if raw[:4] == b'\0\0\0\0':
            start = u('<I', raw, 4)[0]
            end = strings.find(b'\0', start)
            return strings[start:end]
        return raw.rstrip(b'\0')
    symbols = {}
    i = 0
    while i < nsym:
        raw, value, raw_sec, typ, storage, aux = u('<8sIHHBB', b, symptr + i * 18)
        sec = section_number(raw_sec)
        symbols[i] = (symbol_name(raw), value, sec, typ, storage)
        i += 1 + aux
    return b, sections, symbols


def pe(path):
    return pe_bytes(path.read_bytes())


def pe_bytes(b):
    peoff = u('<I', b, 0x3c)[0]; opt = peoff + 24
    assert b[peoff:peoff + 4] == b'PE\0\0' and u('<H', b, opt)[0] == 0x20b, 'expected PE32+'
    n = u('<H', b, peoff + 6)[0]; sh = opt + u('<H', b, peoff + 20)[0]
    sections = []
    for i in range(n):
        h = u('<8sIIIIIIHHI', b, sh + 40 * i)
        sections.append(Section(h[0].rstrip(b'\0'), h[3], h[4], 0, 0, h[9], h[2]))
    return b, sections, opt


def rva_to_raw(sections, rva):
    for sec in sections:
        if sec.rva <= rva < sec.rva + max(sec.size, 1):
            return sec.raw + rva - sec.rva
    raise AssertionError(f'RVA 0x{rva:x} is not in a PE section')


def relocation_mask(obj, sec):
    mask = bytearray(sec.size)
    rel, nrel = relocation_table(obj, sec)
    widths = {1: 8, 2: 4, 3: 4, 4: 4, 5: 4}
    for i in range(nrel):
        off, _, kind = u('<IIH', obj, rel + 10 * i)
        assert kind in widths, f'unsupported relocation type {kind}'
        width = widths[kind]
        assert off + width <= sec.size
        mask[off:off + width] = b'\1' * width
    return mask


def masked_matches(haystack, pattern, mask):
    # Seed from the longest fixed byte run, then confirm every unmasked byte.
    runs = []; start = None
    for i, marked in enumerate(mask + b'\1'):
        if not marked and start is None: start = i
        if marked and start is not None:
            runs.append((i - start, start)); start = None
    assert runs, 'pattern contains no fixed bytes'
    length, offset = max(runs)
    assert length >= 4, f'weak anchor: longest fixed run is {length} bytes'
    seed = pattern[offset:offset + length]
    fixed = fixed_bytes(pattern, mask)
    found = []; at = haystack.find(seed)
    while at >= 0:
        base = at - offset
        if base >= 0 and base + len(pattern) <= len(haystack):
            if all(haystack[base + start:base + start + len(value)] == value
                   for start, value in fixed):
                found.append(base)
        at = haystack.find(seed, at + 1)
    return found


def masked_match_at(haystack, pattern, mask, offset):
    return (0 <= offset and offset + len(pattern) <= len(haystack)
            and all(haystack[offset + start:offset + start + len(value)] == value
                    for start, value in fixed_bytes(pattern, mask)))


def fixed_bytes(pattern, mask):
    assert len(pattern) == len(mask)
    parts = []
    start = None
    for index, marked in enumerate(mask + b'\1'):
        if not marked and start is None:
            start = index
        if marked and start is not None:
            parts.append((start, pattern[start:index]))
            start = None
    return parts


def rust_xdata(obj, sections):
    parts = []; masks = []; origin = []
    cursor = 0
    for index, sec in enumerate(sections, 1):
        if sec.name != b'.xdata': continue
        align_code = (sec.chars >> 20) & 15
        align = 1 if not align_code else 1 << (align_code - 1)
        pad = (-cursor) % align
        parts.append(b'\0' * pad); masks.append(b'\1' * pad); cursor += pad
        parts.append(obj[sec.raw:sec.raw + sec.size]); masks.append(relocation_mask(obj, sec));
        origin.extend((index, i) for i in range(sec.size)); cursor += sec.size
    assert parts, 'no xdata sections'
    return b''.join(parts), b''.join(masks), origin


def rust_data(obj, sections):
    parts = []; masks = []; offsets = {}
    cursor = 0
    for index, sec in enumerate(sections, 1):
        if sec.name != b'.data': continue
        align_code = (sec.chars >> 20) & 15
        align = 1 if not align_code else 1 << (align_code - 1)
        pad = (-cursor) % align
        parts.append(b'\0' * pad); masks.append(b'\1' * pad); cursor += pad
        offsets[index] = cursor
        parts.append(obj[sec.raw:sec.raw + sec.size]); masks.append(relocation_mask(obj, sec))
        cursor += sec.size
    assert parts, 'no data sections'
    return b''.join(parts), b''.join(masks), offsets


def marker_records(exe, pe_sections, expected):
    marker = b'RUSTUNWINDTABLE1'
    hits = []; at = exe.find(marker)
    while at >= 0:
        hits.append(at); at = exe.find(marker, at + 1)
    hits = [i for i in hits if any(s.raw <= i < s.raw + s.size for s in pe_sections)]
    assert len(hits) == 1, f'expected one mapped Rust unwind marker, got {hits}'
    return hits[0], [u('<III', exe, hits[0] + len(marker) + 12 * i) for i in range(expected)]


def exception_directory(exe, pe_sections, opt):
    rva, size = u('<II', exe, opt + 112 + 3 * 8)
    assert rva and size and size % 12 == 0, 'missing or malformed exception directory'
    raw = rva_to_raw(pe_sections, rva)
    return raw, [u('<III', exe, raw + i) for i in range(0, size, 12)]


def parse_direct_handler_binding(direct_map_path, declarations_path):
    direct = {}
    for line in Path(direct_map_path).read_text(errors='replace').splitlines():
        fields = line.split()
        if len(fields) == 2:
            direct.setdefault(fields[0], []).append(fields[1])
    aliases = direct.get('__CxxFrameHandler3', ())
    assert len(aliases) == 1, f'expected one direct alias for __CxxFrameHandler3, got {list(aliases)}'
    alias = aliases[0]
    declarations = {}
    pattern = re.compile(r"^\s*procedure\s+(\w+)\s*;\s*cdecl;\s*external\s+'([^']+)'\s+name\s+'([^']+)'\s*;\s*$", re.IGNORECASE)
    for line in Path(declarations_path).read_text(errors='replace').splitlines():
        match = pattern.fullmatch(line)
        if match:
            declarations.setdefault(match.group(1), []).append((match.group(2), match.group(3)))
    targets = declarations.get(alias, ())
    assert len(targets) == 1, f'expected one Delphi declaration for {alias}, got {list(targets)}'
    dll, export_name = targets[0]
    assert export_name == '__CxxFrameHandler3', (
        f'{alias} declares {dll}!{export_name}, expected __CxxFrameHandler3')
    return alias, export_name.encode('ascii'), dll.encode('ascii').lower()


def parse_map_handler(map_path, pe_sections, symbol_name):
    # The Delphi map's segment offset is relative to its .text segment base.
    text = next(s for s in pe_sections if s.name == b'.text')
    index = map_symbol_index(map_path, text.rva)
    addresses = {address for name, values in index.items()
                 if name == symbol_name or name.endswith('.' + symbol_name)
                 for address in values}
    assert len(addresses) == 1, f'{symbol_name} has {len(addresses)} unique addresses in map: {sorted(addresses)}'
    return next(iter(addresses))


_MAP_INDEX = {}


def map_symbol_index(map_path, text_rva):
    key = (map_path, text_rva)
    if key not in _MAP_INDEX:
        _MAP_INDEX[key] = build_map_symbol_index(map_path, text_rva)
    return _MAP_INDEX[key]


def build_map_symbol_index(map_path, text_rva):
    index = {}
    for line in map_path.read_text(errors='replace').splitlines():
        fields = line.strip().split()
        if len(fields) < 2: continue
        match = re.fullmatch(r'0001:([0-9A-Fa-f]+)', fields[0])
        if not match: continue
        address = text_rva + int(match.group(1), 16)
        symbol = fields[1]
        index.setdefault(symbol, []).append(address)
        if '...' in symbol:
            index.setdefault(symbol.rsplit('...', 1)[1], []).append(address)
        elif re.fullmatch(r'[A-Za-z_][A-Za-z_0-9.]*\.[A-Za-z_][A-Za-z_0-9]*', symbol):
            index.setdefault(symbol.rsplit('.', 1)[1], []).append(address)
    return index


def map_symbol_addresses(index, name):
    return list(index.get(name.decode('ascii', 'replace'), ()))


def self_test_map_symbol_addresses():
    class MapPath:
        def read_text(self, errors=None):
            return (
                ' 0001:00000010       extendedprobe..._owner\n'
                ' 0001:00000020       otherhost..._owner\n'
                ' 0001:00000030       extendedprobe..._owner.127\n'
                ' 0001:00000040       X_owner\n'
                ' 0001:00000050       RustZlib.rustzlib_deflate_free\n'
            )

    index = map_symbol_index(MapPath(), 0x1000)
    assert map_symbol_addresses(index, b'_owner') == [0x1010, 0x1020]
    assert map_symbol_addresses(index, b'rustzlib_deflate_free') == [0x1050]


def verify_handler_import(exe, pe_sections, opt, handler_rva, expected_name, expected_dll):
    raw = rva_to_raw(pe_sections, handler_rva)
    assert exe[raw:raw + 2] == b'\xff\x25', '__CxxFrameHandler3 is not an import thunk'
    iat_rva = handler_rva + 6 + u('<i', exe, raw + 2)[0]
    import_rva, import_size = u('<II', exe, opt + 112 + 8)
    assert import_rva and import_size, 'PE has no import directory'
    pos = rva_to_raw(pe_sections, import_rva); end = pos + import_size
    matched = False
    while pos + 20 <= end:
        oft, _, _, name_rva, first_thunk = u('<IIIII', exe, pos)
        if not any((oft, name_rva, first_thunk)): break
        dll_raw = rva_to_raw(pe_sections, name_rva); dll = exe[dll_raw:exe.find(b'\0', dll_raw)].lower()
        lookup = oft or first_thunk; index = 0
        while True:
            value = u('<Q', exe, rva_to_raw(pe_sections, lookup + 8 * index))[0]
            if not value: break
            if not value >> 63:
                name_raw = rva_to_raw(pe_sections, value) + 2
                name = exe[name_raw:exe.find(b'\0', name_raw)]
                if iat_rva == first_thunk + 8 * index:
                    assert name == expected_name, f'handler thunk imports {name!r}, expected {expected_name!r}'
                    assert dll == expected_dll, f'handler imported from {dll!r}, expected {expected_dll!r}'
                    matched = True
            index += 1
        pos += 20
    assert matched, '__CxxFrameHandler3 not found in msvcrt imports'


def validate(obj_path, exe_path, map_path, mapped_path=None,
             direct_map_path=None, declarations_path=None):
    obj, osecs, symbols = coff(obj_path)
    exe, esecs, opt = pe(exe_path)
    declared_initialized = u('<I', exe, opt + 8)[0]
    actual_initialized = sum(sec.size for sec in esecs if sec.chars & 0x00000040)
    assert declared_initialized == actual_initialized, (
        f'SizeOfInitializedData 0x{declared_initialized:x} != initialized section raw sum '
        f'0x{actual_initialized:x}')
    mapped, msecs, _ = pe(mapped_path or exe_path)
    text = next(s for s in esecs if s.name == b'.text')
    mtext = next(s for s in msecs if s.name == b'.text')
    map_index = map_symbol_index(map_path, text.rva)
    symbols_by_section = {}
    for name, value, secno, typ, _ in symbols.values():
        if value == 0 and typ == 32:
            symbols_by_section.setdefault(secno, []).append(name)
    mapped_text = mapped[mtext.raw:mtext.raw + mtext.size]
    assert hashlib.sha256(exe[text.raw:text.raw + text.size]).digest() == hashlib.sha256(mapped[mtext.raw:mtext.raw + mtext.size]).digest(), 'candidate .text differs from mapped anchor image'

    # Only code sections that metadata references need anchors.  Rust emits some
    # tiny helper COMDATs whose all-relocation bytes make poor standalone seeds.
    required_code = set()
    requires_data = False
    for sec in osecs:
        if sec.name not in (b'.pdata', b'.xdata'): continue
        rel, nrel = relocation_table(obj, sec)
        for ri in range(nrel):
            _, sym, _ = u('<IIH', obj, rel + 10 * ri)
            _, _, target, *_ = symbols[sym]
            if target > 0:
                if osecs[target - 1].name.startswith(b'.text'): required_code.add(target)
                if osecs[target - 1].name == b'.data': requires_data = True
    # Anchor referenced Rust code directly in the independently-linked map PE.
    bases = {}; code_candidates = {}
    for index, sec in enumerate(osecs, 1):
        if index not in required_code: continue
        pattern = obj[sec.raw:sec.raw + sec.size]; mask = relocation_mask(obj, sec)
        map_names = symbols_by_section.get(index, ())
        map_addresses = {address for owner in map_names for address in map_symbol_addresses(map_index, owner)}
        anchored = {address for address in map_addresses
                    if mtext.rva <= address < mtext.rva + mtext.size
                    and masked_match_at(mapped_text, pattern, mask, address - mtext.rva)}
        if len(anchored) == 1:
            bases[index] = next(iter(anchored))
            code_candidates[index] = list(anchored)
            continue
        matches = [mtext.rva + x for x in masked_matches(mapped_text, pattern, mask)]
        assert matches, f'code section {index} has no match in mapped .text'
        code_candidates[index] = matches
        if len(matches) == 1: bases[index] = matches[0]
        else:
            resolved = [address for address in matches if address in map_addresses]
            assert len(resolved) == 1, f'code section {index} has ambiguous bytes and no unique map symbol: {[hex(x) for x in matches]}'
            bases[index] = resolved[0]

    # Locate merged xdata from its own masked bytes, never from candidate pdata.
    xraw, xmask, _ = rust_xdata(obj, osecs)
    xhits = []
    for sec in esecs:
        if not sec.size: continue
        for hit in masked_matches(exe[sec.raw:sec.raw + sec.size], xraw, xmask):
            xhits.append(sec.rva + hit)
    assert len(xhits) == 1, f'expected one independent xdata match, got {[hex(x) for x in xhits]}'
    xbase = xhits[0]
    for index, sec in enumerate(osecs, 1):
        if sec.name == b'.xdata':
            # Derive contribution bases from their known concatenation offsets.
            # This is object layout, not pdata-derived placement.
            offset = 0
            for prior in osecs[:index - 1]:
                if prior.name == b'.xdata':
                    ac = (prior.chars >> 20) & 15; a = 1 if not ac else 1 << (ac - 1)
                    offset += (-offset) % a + prior.size
            ac = (sec.chars >> 20) & 15; a = 1 if not ac else 1 << (ac - 1)
            offset += (-offset) % a
            bases[index] = xbase + offset

    # The linker may discard data that no unwind relocation references.
    if requires_data:
        data_pattern, data_mask, data_offsets = rust_data(obj, osecs)
        data_hits = []
        for sec in esecs:
            if sec.name != b'.data' or not sec.size: continue
            for hit in masked_matches(exe[sec.raw:sec.raw + sec.size], data_pattern, data_mask):
                data_hits.append(sec.rva + hit)
        assert len(data_hits) == 1, f'expected one independent .data match, got {[hex(x) for x in data_hits]}'
        data_base = data_hits[0]
        for index, offset in data_offsets.items():
            bases[index] = data_base + offset

    missing = sorted(sec for sec in required_code if sec not in bases)
    assert not missing, f'code sections lack independent map anchors: {missing}'

    # Original pdata records and relocation fields.
    source = []
    for sec in osecs:
        if sec.name == b'.pdata':
            assert sec.size % 12 == 0
            source += [(sec, off) for off in range(0, sec.size, 12)]
    marker, records = marker_records(exe, esecs, len(source))
    assert len(records) == len(source)
    directory_raw, directory_records = exception_directory(exe, esecs, opt)
    assert not (Counter(records) - Counter(directory_records)), 'embedded Rust records are absent from exception directory'
    for left, right in zip(directory_records, directory_records[1:]):
        assert left[0] < left[1] <= right[0], f'exception directory is unsorted/overlapping: {left}, {right}'
    for begin, end, unwind in directory_records:
        rva_to_raw(esecs, begin); rva_to_raw(esecs, end - 1); rva_to_raw(esecs, unwind)
        assert text.rva <= begin < end <= text.rva + text.size, f'exception range outside .text: {(begin, end, unwind)}'
    if (direct_map_path is None) != (declarations_path is None):
        raise ValueError('direct map and Delphi declarations must be supplied together')
    if direct_map_path is None:
        handler_symbol, handler_name, handler_dll = (
            '__CxxFrameHandler3', b'__CxxFrameHandler3', b'msvcrt.dll')
    else:
        handler_symbol, handler_name, handler_dll = parse_direct_handler_binding(
            direct_map_path, declarations_path)
    handler_rva = parse_map_handler(map_path, esecs, handler_symbol)
    verify_handler_import(exe, esecs, opt, handler_rva, handler_name, handler_dll)
    checked = unknown = 0
    for recno, ((sec, entry), record) in enumerate(zip(source, records)):
        rel, nrel = relocation_table(obj, sec)
        for ri in range(nrel):
            roff, sym, kind = u('<IIH', obj, rel + 10 * ri)
            if not entry <= roff < entry + 12: continue
            assert kind == 3 and roff % 4 == 0
            field = (roff - entry) // 4; name, value, target, *_ = symbols[sym]
            add = u('<I', obj, sec.raw + roff)[0]; actual = record[field]
            if target > 0:
                assert target in bases, f'pdata {recno}: target section {target} has no independent anchor'
                expected = bases[target] + value + add
                assert actual == expected, f'pdata {recno} field {field}: 0x{actual:x} != 0x{expected:x}'
                if field < 2:
                    rva_to_raw(esecs, actual); assert text.rva <= actual < text.rva + text.size, 'pdata code target outside .text'
                checked += 1
            else:
                assert name == b'__CxxFrameHandler3' and actual == handler_rva, f'unknown pdata relocation {name!r}'
                unknown += 1
    # Validate every xdata relocation against independently-derived bases.
    xchecked = xhandler = 0
    for secno, sec in enumerate(osecs, 1):
        if sec.name != b'.xdata': continue
        rel, nrel = relocation_table(obj, sec)
        for ri in range(nrel):
            off, sym, kind = u('<IIH', obj, rel + 10 * ri)
            assert kind == 3
            name, value, target, *_ = symbols[sym]; add = u('<I', obj, sec.raw + off)[0]
            actual = u('<I', exe, rva_to_raw(esecs, bases[secno] + off))[0]
            if target > 0:
                assert target in bases, f'xdata section {secno}: target {target} unanchored'
                expected = bases[target] + value + add
                assert actual == expected, f'xdata section {secno}+0x{off:x}: 0x{actual:x} != 0x{expected:x}'
                xchecked += 1
            else:
                assert name == b'__CxxFrameHandler3' and actual == handler_rva, f'unknown xdata relocation {name!r}'
                xhandler += 1
    print(f'OK records={len(records)} code_anchors={len(required_code)} resolved_code={sum(1 for s in bases if osecs[s-1].name.startswith(b".text"))} xdata_base=0x{xbase:x} pdata_fields={checked} handler_fields={unknown} xdata_relocations={xchecked + xhandler} xdata_handler={xhandler}')
    return marker, xbase, xmask, directory_raw, directory_records


def demo(args):
    if len(args) not in (4, 6): raise SystemExit(__doc__)
    obj, exe, mp, mapped = map(Path, args[:4])
    direct_map, declarations = (map(Path, args[4:]) if len(args) == 6 else (None, None))
    marker, xbase, xmask, directory_raw, directory_records = validate(
        obj, exe, mp, mapped, direct_map, declarations)
    data = exe.read_bytes()
    with tempfile.TemporaryDirectory() as d:
        d = Path(d); bad_p = d / 'bad-pdata.exe'; bad_x = d / 'bad-xdata.exe'
        rust_first = directory_records.index(u('<III', data, marker + 16))
        b = bytearray(data); b[directory_raw + 12 * rust_first] ^= 1; bad_p.write_bytes(b)
        first = next(i for i, flag in enumerate(xmask) if not flag)
        eb, es, _ = pe_bytes(data); b = bytearray(data); b[rva_to_raw(es, xbase + first)] ^= 1; bad_x.write_bytes(b)
        for bad in (bad_p, bad_x):
            command = [sys.executable, __file__, str(obj), str(bad), str(mp), str(mapped)]
            if direct_map is not None:
                command.extend((str(direct_map), str(declarations)))
            result = subprocess.run(command, text=True, capture_output=True)
            assert result.returncode != 0, f'corruption unexpectedly passed: {bad.name}'
            print(f'CORRUPT-CONTROL rejected {bad.name}: {result.stderr.strip().splitlines()[-1]}')


if __name__ == '__main__':
    if sys.argv[1:2] == ['--self-test-map-symbols']:
        self_test_map_symbol_addresses()
        print('PASS map symbol exact-suffix self-test')
        raise SystemExit(0)
    if sys.argv[1:2] == ['--corrupt-demo']:
        demo(sys.argv[2:])
    else:
        if len(sys.argv) not in (4, 5, 7): raise SystemExit(__doc__)
        mapped = Path(sys.argv[4]) if len(sys.argv) >= 5 else None
        direct_map = Path(sys.argv[5]) if len(sys.argv) == 7 else None
        declarations = Path(sys.argv[6]) if len(sys.argv) == 7 else None
        validate(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]),
                 mapped, direct_map, declarations)
