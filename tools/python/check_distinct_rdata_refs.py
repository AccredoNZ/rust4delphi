"""Check anchored Rust .text REL32 references to distinct .rdata contributions."""
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path


def unpack(fmt, data, offset=0):
    return struct.unpack_from(fmt, data, offset)


def section_number(raw):
    return raw - 0x10000 if raw in (0xFFFF, 0xFFFE) else raw


def read_coff(path):
    data = path.read_bytes()
    machine, count, _, symptr, symcount, optional, _ = unpack('<HHIIIHH', data)
    assert machine == 0x8664 and optional == 0, 'expected x64 COFF object'
    strings = data[symptr + symcount * 18:]

    def name(raw):
        raw = raw.rstrip(b'\0')
        if raw.startswith(b'/') and raw[1:].isdigit():
            start = int(raw[1:])
            return strings[start:strings.find(b'\0', start)]
        return raw

    sections = []
    for index in range(count):
        header = unpack('<8sIIIIIIHHI', data, 20 + 40 * index)
        sections.append({
            'name': name(header[0]), 'size': header[3], 'raw': header[4],
            'rel': header[5], 'nrel': header[7], 'chars': header[9],
        })

    def symbol_name(raw):
        if raw[:4] == b'\0\0\0\0':
            start = unpack('<I', raw, 4)[0]
            return strings[start:strings.find(b'\0', start)]
        return raw.rstrip(b'\0')

    symbols = {}
    index = 0
    while index < symcount:
        raw, value, section, typ, storage, aux = unpack(
            '<8sIHHBB', data, symptr + index * 18)
        symbols[index] = (symbol_name(raw), value, section_number(section), typ, storage)
        index += 1 + aux
    return data, sections, symbols


def read_pe(path):
    data = path.read_bytes()
    peoff = unpack('<I', data, 0x3c)[0]
    assert data[peoff:peoff + 4] == b'PE\0\0'
    optional = peoff + 24
    assert unpack('<H', data, optional)[0] == 0x20b, 'expected PE32+'
    count = unpack('<H', data, peoff + 6)[0]
    table = optional + unpack('<H', data, peoff + 20)[0]
    sections = []
    for index in range(count):
        header = unpack('<8sIIIIIIHHI', data, table + 40 * index)
        sections.append({
            'name': header[0].rstrip(b'\0'), 'vsize': header[1],
            'rva': header[2], 'size': header[3], 'raw': header[4],
        })
    return data, sections


def relocations(data, section):
    pointer, count = section['rel'], section['nrel']
    if section['chars'] & 0x01000000:
        assert count == 0xFFFF and pointer, 'invalid COFF relocation-overflow header'
        encoded = unpack('<I', data, pointer)[0]
        assert encoded > 1, 'invalid COFF relocation-overflow count'
        count = encoded - 1
        pointer += 10
    assert not count or pointer + count * 10 <= len(data), 'COFF relocations exceed input data'
    return [unpack('<IIH', data, pointer + 10 * index) for index in range(count)]


def relocation_mask(data, section):
    mask = bytearray(section['size'])
    widths = {1: 8, 2: 4, 3: 4, 4: 4, 5: 4, 6: 4, 7: 4,
              8: 4, 9: 4, 10: 2, 11: 4, 12: 1, 13: 4}
    for offset, _, kind in relocations(data, section):
        assert kind in widths, f'unsupported x64 relocation kind {kind}'
        width = widths[kind]
        assert offset + width <= section['size']
        mask[offset:offset + width] = b'\1' * width
    return mask


def masked_matches(haystack, pattern, mask):
    runs = []
    start = None
    for index, marked in enumerate(mask + b'\1'):
        if not marked and start is None:
            start = index
        if marked and start is not None:
            runs.append((index - start, start))
            start = None
    if not runs:
        return []
    length, offset = max(runs)
    if length < 8:
        return []
    seed = pattern[offset:offset + length]
    fixed = fixed_bytes(pattern, mask)
    found = []
    at = haystack.find(seed)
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


def section_hits(exe, pe_sections, pattern, mask, names=None):
    hits = []
    for section in pe_sections:
        if names is not None and section['name'] not in names:
            continue
        raw = exe[section['raw']:section['raw'] + section['size']]
        for offset in masked_matches(raw, pattern, mask):
            hits.append(section['rva'] + offset)
    return hits


_MAP_INDEX = {}


def map_symbol_index(path, text_rva):
    key = (str(path), text_rva)
    if key not in _MAP_INDEX:
        _MAP_INDEX[key] = build_map_symbol_index(path, text_rva)
    return _MAP_INDEX[key]


def build_map_symbol_index(path, text_rva):
    index = {}
    for line in path.read_text(errors='replace').splitlines():
        fields = line.strip().split()
        if len(fields) < 2:
            continue
        match = re.fullmatch(r'0001:([0-9A-Fa-f]+)', fields[0])
        if not match:
            continue
        address = text_rva + int(match.group(1), 16)
        symbol = fields[1]
        index.setdefault(symbol, set()).add(address)
        if '...' in symbol:
            index.setdefault(symbol.rsplit('...', 1)[1], set()).add(address)
    return index


def map_addresses(index, names):
    return {address for name in names
            for address in index.get(name.decode('ascii', 'replace'), ())}


def consolidated_rdata(obj, sections):
    data = bytearray()
    mask = bytearray()
    offsets = {}
    for secno, section in enumerate(sections, 1):
        if section['name'] != b'.rdata':
            continue
        align_code = (section['chars'] >> 20) & 15
        alignment = 1 if not align_code else 1 << (align_code - 1)
        padding = (-len(data)) % alignment
        data += b'\0' * padding
        mask += b'\1' * padding
        offsets[secno] = len(data)
        data += obj[section['raw']:section['raw'] + section['size']]
        mask += relocation_mask(obj, section)
    assert offsets, 'source object has no .rdata contributions'
    return bytes(data), bytes(mask), offsets


def main(obj_path, exe_path, map_path):
    obj, source, symbols = read_coff(Path(obj_path))
    exe, image = read_pe(Path(exe_path))
    text = next(section for section in image if section['name'] == b'.text')
    text_raw = exe[text['raw']:text['raw'] + text['size']]
    symbols_by_section = {}
    for name, value, owner, typ, _ in symbols.values():
        if value == 0 and typ == 32:
            symbols_by_section.setdefault(owner, []).append(name)
    mapped_symbols = map_symbol_index(Path(map_path), text['rva'])
    symbols_by_section = {}
    for name, value, owner, typ, _ in symbols.values():
        if value == 0 and typ == 32:
            symbols_by_section.setdefault(owner, []).append(name)
    mapped_symbols = map_symbol_index(Path(map_path), text['rva'])

    code_bases = {}
    relevant_sections = set()
    for secno, section in enumerate(source, 1):
        if not section['name'].startswith(b'.text'):
            continue
        relevant = []
        for offset, symbol, kind in relocations(obj, section):
            _, _, target, _, _ = symbols[symbol]
            if 4 <= kind <= 9 and target > 0 and source[target - 1]['name'] == b'.rdata':
                relevant.append((offset, symbol, kind))
        if not relevant:
            continue
        relevant_sections.add(secno)
        pattern = obj[section['raw']:section['raw'] + section['size']]
        mask = relocation_mask(obj, section)
        mapped = map_addresses(mapped_symbols, symbols_by_section.get(secno, ()))
        anchored = {address for address in mapped
                    if text['rva'] <= address < text['rva'] + text['size']
                    and masked_match_at(text_raw, pattern, mask, address - text['rva'])}
        hits = list(anchored) if len(anchored) == 1 else section_hits(exe, image, pattern, mask, {b'.text'})
        if len(hits) != 1:
            hits = [hit for hit in hits if hit in mapped]
        if len(hits) == 1:
            code_bases[secno] = (hits[0], relevant)

    pattern, mask, rdata_offsets = consolidated_rdata(obj, source)
    rdata_hits = section_hits(exe, image, pattern, mask)
    assert len(rdata_hits) == 1, (
        f'expected one source-anchored consolidated .rdata block, got '
        f'{[hex(hit) for hit in rdata_hits]}')
    rdata_base = rdata_hits[0]

    checked = []
    checked_raws = []
    failures = []
    for secno, (code_base, refs) in code_bases.items():
        section = source[secno - 1]
        for offset, symbol, kind in refs:
            name, value, target, _, _ = symbols[symbol]
            addend = unpack('<i', obj, section['raw'] + offset)[0]
            adjustment = kind - 4
            site_rva = code_base + offset
            site_raw = text['raw'] + site_rva - text['rva']
            displacement = unpack('<i', exe, site_raw)[0]
            actual = site_rva + 4 + adjustment + displacement
            expected = rdata_base + rdata_offsets[target] + value + addend
            item = (secno, offset, target, expected, actual, name)
            checked.append(item)
            checked_raws.append(site_raw)
            if actual != expected:
                failures.append(item)

    distinct = {(target, expected) for _, _, target, expected, _, _ in checked}
    assert len(checked) >= 4, f'only {len(checked)} independently anchored references'
    assert len(distinct) >= 4, f'only {len(distinct)} distinct anchored targets'
    assert not failures, '\n'.join(
        f'text section {secno}+0x{offset:x} targets 0x{actual:x}, expected '
        f'rdata section {target} at 0x{expected:x} via {name!r}'
        for secno, offset, target, expected, actual, name in failures)
    skipped = sorted(relevant_sections - code_bases.keys())
    print(f'OK anchored_references={len(checked)} distinct_targets={len(distinct)} '
          f'relevant_code_sections={len(relevant_sections)} anchored_code_sections={len(code_bases)} '
          f'skipped_code_sections={len(skipped)} skipped={skipped} rdata_base=0x{rdata_base:x}')
    return checked_raws[0]


def corrupt_demo(arguments):
    obj_path, exe_path, map_path = map(Path, arguments)
    site_raw = main(obj_path, exe_path, map_path)
    with tempfile.TemporaryDirectory() as directory:
        bad = Path(directory) / 'bad-rdata-reference.exe'
        shutil.copyfile(exe_path, bad)
        data = bytearray(bad.read_bytes())
        data[site_raw] ^= 1
        bad.write_bytes(data)
        result = subprocess.run(
            [sys.executable, __file__, str(obj_path), str(bad), str(map_path)],
            text=True, capture_output=True)
        assert result.returncode != 0, 'corrupted .text REL32 reference unexpectedly passed'
        print('CORRUPT-CONTROL rejected bad-rdata-reference.exe: ' +
              result.stderr.strip().splitlines()[-1])


if __name__ == '__main__':
    if sys.argv[1:2] == ['--corrupt-demo']:
        if len(sys.argv) != 5:
            raise SystemExit('usage: check_distinct_rdata_refs.py --corrupt-demo rust-original.obj candidate.exe candidate.map')
        corrupt_demo(sys.argv[2:])
    else:
        if len(sys.argv) != 4:
            raise SystemExit('usage: check_distinct_rdata_refs.py rust-original.obj candidate.exe candidate.map')
        main(*sys.argv[1:])
