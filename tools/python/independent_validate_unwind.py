"""Independently validate Rust Win64 unwind metadata in a Delphi-linked PE.

Usage: python independent_validate.py rust-original.obj merged.exe extendedprobe.map mapped-anchor.exe
       python independent_validate.py --corrupt-demo rust-original.obj merged.exe extendedprobe.map mapped-anchor.exe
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
        raw, value, sec, typ, storage, aux = u('<8sIhHBB', b, symptr + i * 18)
        symbols[i] = (symbol_name(raw), value, sec, typ, storage)
        i += 1 + aux
    return b, sections, symbols


def pe(path):
    b = path.read_bytes(); peoff = u('<I', b, 0x3c)[0]; opt = peoff + 24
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


def relocation_width(kind):
    widths = {1: 8, 2: 4, 3: 4, 4: 4, 5: 4, 6: 4, 7: 4,
              8: 4, 9: 4, 10: 2, 11: 4, 12: 1, 13: 4}
    assert kind in widths, f'unsupported AMD64 relocation type {kind}'
    return widths[kind]


def relocation_mask(obj, sec):
    mask = bytearray(sec.size)
    for i in range(sec.nrel):
        off, _, kind = u('<IIH', obj, sec.rel + 10 * i)
        width = relocation_width(kind)
        assert off + width <= sec.size
        mask[off:off + width] = b'\1' * width
    return mask


def masked_matches(haystack, pattern, mask, minimum_seed=4):
    # Seed from the longest fixed byte run, then confirm every unmasked byte.
    runs = []; start = None
    for i, marked in enumerate(mask + b'\1'):
        if not marked and start is None: start = i
        if marked and start is not None:
            runs.append((i - start, start)); start = None
    assert runs, 'pattern contains no fixed bytes'
    length, offset = max(runs)
    if length < minimum_seed: return []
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


def marker_records(exe, pe_sections, expected):
    marker = b'RUSTUNWINDTABLE1'
    hits = []
    at = exe.find(marker)
    while at >= 0:
        hits.append(at)
        at = exe.find(marker, at + 1)
    hits = [i for i in hits if any(s.raw <= i < s.raw + s.size for s in pe_sections)]
    assert len(hits) == 1, f'expected one mapped Rust unwind marker, got {hits}'
    return hits[0], [u('<III', exe, hits[0] + len(marker) + 12 * i) for i in range(expected)]


def exception_directory(exe, pe_sections, opt):
    rva, size = u('<II', exe, opt + 112 + 3 * 8)
    assert rva and size and size % 12 == 0, 'missing or malformed exception directory'
    raw = rva_to_raw(pe_sections, rva)
    return raw, [u('<III', exe, raw + i) for i in range(0, size, 12)]


def parse_map_handler(map_path, pe_sections):
    # The Delphi map's segment offset is relative to its .text segment base.
    text = next(s for s in pe_sections if s.name == b'.text')
    for line in map_path.read_text(errors='replace').splitlines():
        if '__CxxFrameHandler3' not in line: continue
        token = line.strip().split()[0]
        seg, off = token.split(':')
        if seg == '0001': return text.rva + int(off, 16)
    raise AssertionError('__CxxFrameHandler3 missing from map')


def map_symbol_addresses(map_path, text_rva, name):
    needle = name.decode('ascii', 'replace')
    found = []
    for line in map_path.read_text(errors='replace').splitlines():
        fields = line.strip().split()
        if len(fields) < 2 or not fields[0].startswith('0001:'): continue
        if fields[1] != needle and not fields[1].endswith('...' + needle): continue
        match = re.fullmatch(r'0001:([0-9A-Fa-f]+)', fields[0])
        if match: found.append(text_rva + int(match.group(1), 16))
    return found


def map_data_segments(map_path):
    segments = set()
    for line in map_path.read_text(errors='replace').splitlines():
        fields = line.strip().split()
        if len(fields) >= 4 and re.fullmatch(r'[0-9A-Fa-f]{4}:[0-9A-Fa-f]{16}', fields[0]):
            if fields[-2].lower() == '.data' and fields[-1].upper() == 'DATA':
                segments.add(int(fields[0][:4], 16))
        if len(fields) >= 4 and re.fullmatch(r'[0-9A-Fa-f]{4}:[0-9A-Fa-f]{8}', fields[0]):
            classes = {item[2:] for item in fields[2:] if item.startswith('C=')}
            sections = {item[2:].lower() for item in fields[2:] if item.startswith('S=')}
            if 'DATA' in classes and '.data' in sections:
                segments.add(int(fields[0][:4], 16))
    return segments


def map_data_symbol_offsets(map_path, names):
    wanted = {name.decode('ascii', 'replace') for name in names}
    segments = map_data_segments(map_path)
    found = []
    for line in map_path.read_text(errors='replace').splitlines():
        match = re.match(r'\s*([0-9A-Fa-f]{4}):([0-9A-Fa-f]+)\s+(\S+)', line)
        if not match or int(match.group(1), 16) not in segments:
            continue
        name = match.group(3)
        if name in wanted or any(name.endswith('...' + item) for item in wanted):
            found.append((int(match.group(1), 16), int(match.group(2), 16), name))
    return found


def data_pattern_matches(exe, pe_sections, sec, pattern, mask, base):
    for image_sec in pe_sections:
        if image_sec.name != b'.data' or not (image_sec.chars & 0x80000000) or not (image_sec.chars & 0x40):
            continue
        offset = base - image_sec.rva
        if offset < 0 or offset + sec.size > image_sec.size:
            continue
        candidate = exe[image_sec.raw + offset:image_sec.raw + offset + sec.size]
        if all(candidate[start:start + len(value)] == value
               for start, value in fixed_bytes(pattern, mask)):
            return True
    return False


def independent_data_bases(obj, osecs, symbols, exe, esecs, map_path, require=False):
    referenced = {}
    for source_no, source_sec in enumerate(osecs, 1):
        if source_sec.name != b'.xdata':
            continue
        for ri in range(source_sec.nrel):
            off, sym, _ = u('<IIH', obj, source_sec.rel + 10 * ri)
            name, value, target, *_ = symbols[sym]
            if target > 0 and osecs[target - 1].name == b'.data':
                referenced.setdefault(target, []).append((source_no, off, name, value,
                                                          u('<I', obj, source_sec.raw + off)[0]))
    if require:
        assert referenced, '--require-data-relocation: no xdata relocation targets a positive-section .data contribution'
    if not referenced:
        return {}, 0

    bases = {}
    data_sections = [image_sec for image_sec in esecs
                     if image_sec.name == b'.data' and image_sec.chars & 0x80000000 and image_sec.chars & 0x40]
    assert data_sections, 'candidate PE has no initialized writable .data section'
    for target, refs in referenced.items():
        sec = osecs[target - 1]
        pattern = obj[sec.raw:sec.raw + sec.size]
        mask = relocation_mask(obj, sec)
        assert any(not marked for marked in mask), (
            f'data section {target} has no fixed source bytes for independent anchoring')
        hits = []
        for image_sec in data_sections:
            raw = exe[image_sec.raw:image_sec.raw + image_sec.size]
            hits.extend(image_sec.rva + hit for hit in masked_matches(raw, pattern, mask, minimum_seed=1))
        hits = sorted(set(hits))
        if len(hits) == 1:
            bases[target] = hits[0]
            continue

        map_segments = map_data_segments(map_path)
        assert len(map_segments) == 1 and len(data_sections) == 1, (
            f'data section {target} needs map fallback but has {len(map_segments)} DATA segments '
            f'and {len(data_sections)} writable PE .data sections')
        data_segment = next(iter(map_segments))
        owners = [(name, value) for name, value, owner, _, _ in symbols.values()
                  if owner == target and name]
        offsets = map_data_symbol_offsets(map_path, [name for name, _ in owners])
        mapped = set()
        for name, value in owners:
            for segment, offset, map_name in offsets:
                if segment != data_segment:
                    continue
                if map_name == name.decode('ascii', 'replace') or map_name.endswith('...' + name.decode('ascii', 'replace')):
                    image_sec = data_sections[0]
                    candidate = image_sec.rva + offset - value
                    if data_pattern_matches(exe, esecs, sec, pattern, mask, candidate):
                        mapped.add(candidate)
        assert len(mapped) == 1, (
            f'data section {target} has {len(hits)} byte anchors and {len(mapped)} unique '
            f'map-anchored candidates; refs={[(s, hex(o), n.decode("ascii", "replace"), hex(v), hex(a)) for s, o, n, v, a in refs]}; '
            f'owners={[n.decode("ascii", "replace") for n, _ in owners]}; '
            f'map_data_segments={sorted(map_data_segments(map_path))}')
        bases[target] = next(iter(mapped))
    return bases, sum(len(items) for items in referenced.values())


def self_test_map_symbol_addresses():
    class MapPath:
        def read_text(self, errors=None):
            return (
                ' 0001:00000010       extendedprobe..._owner\n'
                ' 0001:00000020       otherhost..._owner\n'
                ' 0001:00000030       extendedprobe..._owner.127\n'
                ' 0001:00000040       X_owner\n'
            )

    assert map_symbol_addresses(MapPath(), 0x1000, b'_owner') == [0x1010, 0x1020]


def verify_handler_import(exe, pe_sections, opt, handler_rva):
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
                if name == b'__CxxFrameHandler3':
                    assert dll == b'msvcrt.dll', f'handler imported from {dll!r}'
                    assert iat_rva == first_thunk + 8 * index, 'handler thunk does not target its msvcrt IAT slot'
                    matched = True
            index += 1
        pos += 20
    assert matched, '__CxxFrameHandler3 not found in msvcrt imports'


def validate(obj_path, exe_path, map_path, mapped_path=None, require_data_relocation=False):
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
    assert hashlib.sha256(exe[text.raw:text.raw + text.size]).digest() == hashlib.sha256(mapped[mtext.raw:mtext.raw + mtext.size]).digest(), 'candidate .text differs from mapped anchor image'

    # Only code sections that metadata references need anchors.  Rust emits some
    # tiny helper COMDATs whose all-relocation bytes make poor standalone seeds.
    required_code = set()
    for sec in osecs:
        if sec.name not in (b'.pdata', b'.xdata'): continue
        for ri in range(sec.nrel):
            _, sym, _ = u('<IIH', obj, sec.rel + 10 * ri)
            _, _, target, *_ = symbols[sym]
            if target > 0 and osecs[target - 1].name.startswith(b'.text'): required_code.add(target)
    # Anchor referenced Rust code directly in the independently-linked map PE.
    bases = {}; code_candidates = {}
    for index, sec in enumerate(osecs, 1):
        if index not in required_code: continue
        pattern = obj[sec.raw:sec.raw + sec.size]; matches = masked_matches(mapped[mtext.raw:mtext.raw + mtext.size], pattern, relocation_mask(obj, sec))
        matches = [mtext.rva + x for x in matches]
        assert matches, f'code section {index} has no match in mapped .text'
        code_candidates[index] = matches
        if len(matches) == 1: bases[index] = matches[0]
        else:
            owners = [name for name, value, secno, typ, _ in symbols.values()
                      if secno == index and value == 0 and typ == 32]
            map_addresses = {address for owner in owners for address in map_symbol_addresses(map_path, text.rva, owner)}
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
    handler_rva = parse_map_handler(map_path, esecs)
    verify_handler_import(exe, esecs, opt, handler_rva)
    checked = unknown = 0
    for recno, ((sec, entry), record) in enumerate(zip(source, records)):
        for ri in range(sec.nrel):
            roff, sym, kind = u('<IIH', obj, sec.rel + 10 * ri)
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
    # Independently anchor writable data contributions referenced by unwind metadata.
    data_bases, data_relocations = independent_data_bases(
        obj, osecs, symbols, exe, esecs, map_path, require=require_data_relocation)
    bases.update(data_bases)

    # Validate every xdata relocation against independently-derived bases.
    xchecked = xhandler = 0
    data_site_raw = None
    for secno, sec in enumerate(osecs, 1):
        if sec.name != b'.xdata': continue
        for ri in range(sec.nrel):
            off, sym, kind = u('<IIH', obj, sec.rel + 10 * ri)
            assert kind == 3
            name, value, target, *_ = symbols[sym]; add = u('<I', obj, sec.raw + off)[0]
            actual = u('<I', exe, rva_to_raw(esecs, bases[secno] + off))[0]
            if target > 0:
                target_name = osecs[target - 1].name.decode('ascii', 'replace')
                source_name = sec.name.decode('ascii', 'replace')
                assert target in bases, (
                    f'xdata source {source_name} section {secno}+0x{off:x} targets '
                    f'{target_name} section {target} via {name.decode("ascii", "replace")!r}; '
                    f'value=0x{value:x} addend=0x{add:x}; no independent target base')
                expected = bases[target] + value + add
                assert actual == expected, (
                    f'xdata source {source_name} section {secno}+0x{off:x} targets '
                    f'{target_name} section {target} via {name.decode("ascii", "replace")!r}; '
                    f'value=0x{value:x} addend=0x{add:x}; actual=0x{actual:x} expected=0x{expected:x}')
                if target_name == '.data':
                    print(f'DATA-RELOCATION source={source_name}:{secno}+0x{off:x} target={target_name}:{target} '
                          f'symbol={name.decode("ascii", "replace")} value=0x{value:x} addend=0x{add:x} '
                          f'actual=0x{actual:x} expected=0x{expected:x}')
                    if data_site_raw is None:
                        data_site_raw = rva_to_raw(esecs, bases[secno] + off)
                xchecked += 1
            else:
                assert name == b'__CxxFrameHandler3' and actual == handler_rva, f'unknown xdata relocation {name!r}'
                xhandler += 1
    print(f'OK records={len(records)} code_anchors={len(required_code)} resolved_code={sum(1 for s in bases if osecs[s-1].name.startswith(b".text"))} xdata_base=0x{xbase:x} pdata_fields={checked} handler_fields={unknown} xdata_relocations={xchecked + xhandler} xdata_handler={xhandler}')
    return marker, xbase, xmask, directory_raw, directory_records, data_site_raw


def demo(args, require_data_relocation=False):
    obj, exe, mp, mapped = map(Path, args)
    marker, xbase, xmask, directory_raw, directory_records, data_site_raw = validate(
        obj, exe, mp, mapped, require_data_relocation=require_data_relocation)
    with tempfile.TemporaryDirectory() as d:
        d = Path(d); bad_p = d / 'bad-pdata.exe'; bad_x = d / 'bad-xdata.exe'
        bad_data = d / 'bad-xdata-data-relocation.exe'
        shutil.copyfile(exe, bad_p); shutil.copyfile(exe, bad_x)
        rust_first = directory_records.index(next(record for record in directory_records if record == u('<III', exe.read_bytes(), marker + 16)))
        b = bytearray(bad_p.read_bytes()); b[directory_raw + 12 * rust_first] ^= 1; bad_p.write_bytes(b)
        first = next(i for i, flag in enumerate(xmask) if not flag)
        eb, es, _ = pe(exe); b = bytearray(bad_x.read_bytes()); b[rva_to_raw(es, xbase + first)] ^= 1; bad_x.write_bytes(b)
        cases = [(bad_p, False), (bad_x, False)]
        if require_data_relocation:
            assert data_site_raw is not None, '--require-data-relocation did not identify a linked data target field'
            shutil.copyfile(exe, bad_data)
            b = bytearray(bad_data.read_bytes()); b[data_site_raw] ^= 1; bad_data.write_bytes(b)
            cases.append((bad_data, True))
        for bad, is_data in cases:
            command = [sys.executable, __file__]
            if require_data_relocation: command.append('--require-data-relocation')
            command += [str(obj), str(bad), str(mp), str(mapped)]
            result = subprocess.run(command, text=True, capture_output=True)
            assert result.returncode != 0, f'corruption unexpectedly passed: {bad.name}'
            detail = result.stderr.strip().splitlines()[-1]
            if is_data:
                assert 'xdata source .xdata section' in detail and 'actual=0x' in detail and 'expected=0x' in detail, (
                    f'data relocation control failed outside the relocation comparison: {detail}')
            print(f'CORRUPT-CONTROL rejected {bad.name}: {detail}')


if __name__ == '__main__':
    if sys.argv[1:2] == ['--self-test-map-symbols']:
        self_test_map_symbol_addresses()
        print('PASS map symbol exact-suffix self-test')
        raise SystemExit(0)
    require_data_relocation = '--require-data-relocation' in sys.argv
    args = [arg for arg in sys.argv[1:] if arg != '--require-data-relocation']
    if args[0:1] == ['--corrupt-demo']:
        demo(args[1:], require_data_relocation)
    else:
        if len(args) not in (3, 4): raise SystemExit(__doc__)
        validate(Path(args[0]), Path(args[1]), Path(args[2]),
                 Path(args[3]) if len(args) == 4 else None,
                 require_data_relocation=require_data_relocation)
