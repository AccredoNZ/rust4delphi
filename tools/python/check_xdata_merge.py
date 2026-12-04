import hashlib
import shutil
import struct
import sys
import tempfile
from pathlib import Path


def coff(path):
    data = path.read_bytes()
    if len(data) < 20:
        raise ValueError('truncated COFF header')
    machine, count, _, symptr, symcount, optional, _ = struct.unpack_from('<HHIIIHH', data)
    if machine != 0x014c or optional != 0:
        raise ValueError('expected i686 COFF object')
    if 20 + count * 40 > len(data) or symptr + symcount * 18 + 4 > len(data):
        raise ValueError('invalid COFF table bounds')
    strings_at = symptr + symcount * 18
    strings_size = struct.unpack_from('<I', data, strings_at)[0]
    if strings_size < 4 or strings_at + strings_size != len(data):
        raise ValueError('invalid COFF string table')
    strings = data[strings_at:]

    def name(field):
        if field[:1] == b'/':
            start = int(field[1:].split(b'\0', 1)[0])
        elif field[:4] == b'\0\0\0\0':
            start = struct.unpack_from('<I', field, 4)[0]
        else:
            return field.split(b'\0', 1)[0]
        if start < 4 or start >= len(strings):
            raise ValueError(f'invalid string-table offset {start}')
        end = strings.find(b'\0', start)
        if end < 0:
            raise ValueError('unterminated COFF string')
        return strings[start:end]

    sections = []
    for index in range(count):
        header = struct.unpack_from('<8sIIIIIIHHI', data, 20 + 40 * index)
        raw_size, raw_at, rel_at, rel_count = header[3], header[4], header[5], header[7]
        uninitialized = bool(header[9] & 0x80)
        if raw_size and not uninitialized and (not raw_at or raw_at + raw_size > symptr):
            raise ValueError(f'invalid raw section {index + 1}')
        if rel_count and (not rel_at or rel_at + rel_count * 10 > symptr):
            raise ValueError(f'invalid relocations for section {index + 1}')
        raw = data[raw_at:raw_at + raw_size] if raw_size and raw_at else b''
        relocs = [struct.unpack_from('<IIH', data, rel_at + 10 * item)
                  for item in range(rel_count)] if rel_count else []
        sections.append({'name': name(header[0]), 'header': header,
                         'raw': raw, 'relocs': relocs})

    symbols = []
    index = 0
    while index < symcount:
        at = symptr + index * 18
        record = data[at:at + 18]
        field, value, section, typ, storage, aux = struct.unpack('<8sIhHBB', record)
        if index + 1 + aux > symcount:
            raise ValueError(f'invalid auxiliary count at symbol {index}')
        auxiliaries = [data[at + 18 * item:at + 18 * (item + 1)]
                       for item in range(1, aux + 1)]
        symbols.append({'index': index, 'name': name(field), 'value': value,
                        'section': section, 'record': record, 'aux': auxiliaries,
                        'type': typ, 'storage': storage, 'aux_count': aux})
        index += 1 + aux
    if index != symcount:
        raise ValueError('invalid COFF symbol table')
    return {'data': data, 'sections': sections, 'symbols': symbols, 'symbol_ptr': symptr}


def verify(original_path, merged_path):
    original_path, merged_path = Path(original_path), Path(merged_path)
    original, merged = coff(original_path), coff(merged_path)
    source_xdata = [(number, section) for number, section in enumerate(original['sections'], 1)
                    if section['name'] == b'.xdata']
    target_xdata = [(number, section) for number, section in enumerate(merged['sections'], 1)
                    if section['name'] == b'.xdata']
    if not source_xdata or len(target_xdata) != 1:
        raise ValueError('expected source xdata contributions and exactly one merged .xdata')
    merged_number, target = target_xdata[0]
    max_alignment = 1
    expected_payload = bytearray()
    offsets = {}
    expected_relocs = []
    for number, section in source_xdata:
        chars = section['header'][9]
        align_bits = (chars >> 20) & 15
        alignment = 1 if not align_bits else 1 << (align_bits - 1)
        max_alignment = max(max_alignment, alignment)
        expected_payload.extend(bytes((-len(expected_payload)) % alignment))
        offsets[number] = len(expected_payload)
        expected_relocs.extend((offset + offsets[number], symbol, kind)
                               for offset, symbol, kind in section['relocs'])
        expected_payload.extend(section['raw'])
    expected_chars = 0x40000040 | (max_alignment.bit_length() << 20)
    if target['header'][9] != expected_chars:
        raise ValueError(f'merged .xdata flags/alignment mismatch: 0x{target["header"][9]:08x} != 0x{expected_chars:08x}')
    if target['raw'] != bytes(expected_payload):
        raise ValueError('merged .xdata bytes do not preserve aligned source contributions')
    if target['relocs'] != expected_relocs:
        raise ValueError('merged .xdata relocations do not preserve and rebase every source relocation')
    if len(merged['sections']) != len(original['sections']) - len(source_xdata) + 1:
        raise ValueError('unexpected section count after merge')

    remap = {}
    next_number = 1
    for old_number, section in enumerate(original['sections'], 1):
        if section['name'] not in (b'.xdata',):
            remap[old_number] = next_number
            next_number += 1
    if next_number != merged_number:
        raise ValueError('merged section number does not follow retained contributions')
    kept = [section for section in original['sections'] if section['name'] != b'.xdata']
    for output_section, source_section in zip(merged['sections'][:merged_number - 1], kept):
        if (output_section['name'] != source_section['name'] or
                output_section['raw'] != source_section['raw'] or
                output_section['relocs'] != source_section['relocs']):
            raise ValueError('non-xdata section bytes or relocations changed')
        if output_section['header'][3] != source_section['header'][3]:
            raise ValueError('non-xdata section size changed')
        if output_section['header'][9] != source_section['header'][9]:
            raise ValueError('non-xdata section characteristics changed')
        if source_section['header'][8] != 0:
            raise ValueError('line-number tables are outside the proven transform contract')

    if len(original['symbols']) != len(merged['symbols']):
        raise ValueError('symbol records changed')
    for before, after in zip(original['symbols'], merged['symbols']):
        identity = ('index', 'name', 'type', 'storage', 'aux_count')
        if tuple(before[key] for key in identity) != tuple(after[key] for key in identity):
            raise ValueError(f'symbol identity/type/aux-count changed at index {before["index"]}')
        old_section = before['section']
        if old_section in offsets:
            expected_section = merged_number
            expected_value = before['value'] + offsets[old_section]
        elif old_section > 0:
            expected_section = remap[old_section]
            expected_value = before['value']
        else:
            expected_section = old_section
            expected_value = before['value']
        expected_record = bytearray(before['record'])
        struct.pack_into('<Ih', expected_record, 8, expected_value, expected_section)
        if after['record'] != bytes(expected_record):
            raise ValueError(f'symbol record changed outside section/value rebasing at index {before["index"]}')
        expected_aux = list(before['aux'])
        if (old_section in offsets and before['storage'] == 3 and before['aux_count'] and
                before['name'] == b'.xdata'):
            expected_aux[0] = struct.pack('<IHHIhB3s', len(expected_payload), len(expected_relocs),
                                          0, 0, 0, 0, b'\0\0\0')
        elif old_section > 0 and before['storage'] == 3 and before['aux_count'] and (
                before['name'] == original['sections'][old_section - 1]['name']):
            aux = bytearray(expected_aux[0])
            associated = struct.unpack_from('<h', aux, 12)[0]
            if associated > 0:
                if associated not in offsets and associated not in remap:
                    raise ValueError(f'invalid COMDAT parent section {associated}')
                struct.pack_into('<h', aux, 12, merged_number if associated in offsets else remap[associated])
            expected_aux[0] = bytes(aux)
        if after['aux'] != expected_aux:
            raise ValueError(f'symbol auxiliary data changed incorrectly at index {before["index"]}')
    print(f'OK xdata_contributions={len(source_xdata)} bytes={len(expected_payload)} '
          f'relocations={len(expected_relocs)} retained_sections={len(kept)}')


def corruption_control(original, merged):
    original, merged = Path(original), Path(merged)
    source, candidate = coff(original), coff(merged)
    cases = []

    xdata = next(section for section in candidate['sections'] if section['name'] == b'.xdata')
    if not xdata['raw'] or not xdata['relocs']:
        raise ValueError('xdata corruption controls require bytes and relocations')
    changed = bytearray(candidate['data'])
    changed[xdata['header'][4]] ^= 1
    cases.append(('xdata byte', changed))
    changed = bytearray(candidate['data'])
    section_number = next(n for n, section in enumerate(candidate['sections'], 1) if section['name'] == b'.xdata')
    characteristics_at = 20 + 40 * (section_number - 1) + 36
    chars = struct.unpack_from('<I', changed, characteristics_at)[0]
    struct.pack_into('<I', changed, characteristics_at, chars ^ 0x1000)
    cases.append(('merged xdata flags', changed))

    old_xdata = [(n, s) for n, s in enumerate(source['sections'], 1) if s['name'] == b'.xdata']
    remap = {}
    retained = 0
    for n, section in enumerate(source['sections'], 1):
        if section['name'] != b'.xdata':
            retained += 1
            remap[n] = retained
    bss = next(((n, section) for n, section in enumerate(source['sections'], 1)
                if section['header'][9] & 0x80 and section['header'][3] > 0), None)
    if bss is None:
        raise ValueError('proof fixture has no nonzero BSS section')
    bss_out = remap[bss[0]]
    changed = bytearray(candidate['data'])
    size_field = 20 + 40 * (bss_out - 1) + 16
    struct.pack_into('<I', changed, size_field, candidate['sections'][bss_out - 1]['header'][3] + 1)
    cases.append(('BSS size', changed))

    changed = bytearray(candidate['data'])
    relocation_ptr = xdata['header'][5]
    symbol_index = struct.unpack_from('<I', changed, relocation_ptr + 4)[0]
    struct.pack_into('<I', changed, relocation_ptr + 4, symbol_index ^ 1)
    cases.append(('xdata relocation symbol index', changed))

    associative = None
    for symbol in source['symbols']:
        sec = symbol['section']
        if sec <= 0 or symbol['storage'] != 3 or symbol['aux_count'] != 1:
            continue
        if symbol['name'] != source['sections'][sec - 1]['name']:
            continue
        associated = struct.unpack_from('<h', symbol['aux'][0], 12)[0]
        if associated > 0:
            associative = symbol
            break
    if associative is None:
        raise ValueError('proof fixture has no associative COMDAT section symbol')
    changed = bytearray(candidate['data'])
    aux_association_at = candidate['symbol_ptr'] + (associative['index'] + 1) * 18 + 12
    current = struct.unpack_from('<h', changed, aux_association_at)[0]
    struct.pack_into('<h', changed, aux_association_at, current ^ 1)
    cases.append(('COMDAT parent auxiliary section', changed))

    with tempfile.TemporaryDirectory(prefix='xdata-merge-control-') as directory:
        for label, contents in cases:
            bad = Path(directory) / (label.replace(' ', '-') + '.obj')
            bad.write_bytes(contents)
            try:
                verify(original, bad)
            except (ValueError, AssertionError):
                print(f'PASS corruption control rejected altered {label}')
                continue
            raise ValueError(f'corruption control unexpectedly accepted altered {label}')


if __name__ == '__main__':
    if sys.argv[1:2] == ['--corrupt-demo']:
        if len(sys.argv) != 4:
            raise SystemExit('usage: check_xdata_merge.py --corrupt-demo ORIGINAL.obj MERGED.obj')
        verify(sys.argv[2], sys.argv[3])
        corruption_control(sys.argv[2], sys.argv[3])
    elif len(sys.argv) == 3:
        verify(sys.argv[1], sys.argv[2])
    else:
        raise SystemExit('usage: check_xdata_merge.py ORIGINAL.obj MERGED.obj')

