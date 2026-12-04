"""Extract pinned MSVC CRT type_info and delete objects for the panic probe."""
import argparse
import hashlib
import json
import struct
import subprocess
import sys
from pathlib import Path

MEMBERS = (
    ('std_type_info_static.obj', 'typeinfo.obj'),
    ('delete_scalar_size.obj', 'sizeddelete.obj'),
    ('delete_scalar.obj', 'delete.obj'),
)
MACHINES = {'win32': 0x014C, 'win64': 0x8664}
RAW_TYPEINFO = 'typeinfo-original.obj'


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest().upper()


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest().upper()


def run_bytes(command):
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode:
        raise RuntimeError(
            f"command failed ({result.returncode}): {command!r}: "
            f"{result.stderr.decode(errors='replace').strip()}")
    return result.stdout


def archive_member(llvm_ar, archive, basename):
    members = run_bytes([str(llvm_ar), 't', str(archive)]).decode(errors='replace').splitlines()
    matches = [item.strip() for item in members
               if Path(item.strip().replace('\\', '/')).name == basename]
    if len(matches) != 1:
        raise RuntimeError(f'{archive}: expected one {basename} member, found {len(matches)}')
    return matches[0]


def extract(llvm_ar, archive, member):
    return run_bytes([str(llvm_ar), 'p', str(archive), member])


def symbol_name(raw, strings):
    if raw[:4] == b'\0\0\0\0':
        offset = struct.unpack_from('<I', raw, 4)[0]
        if offset < 4 or offset >= len(strings):
            raise RuntimeError(f'invalid COFF string-table offset {offset}')
        end = strings.find(b'\0', offset)
        if end < 0:
            raise RuntimeError(f'unterminated COFF symbol name at {offset}')
        return strings[offset:end]
    return raw.rstrip(b'\0')


def parse_coff(data):
    if len(data) < 20:
        raise RuntimeError('extracted data is not a COFF object')
    machine, section_count, _, symbol_pointer, symbol_count, optional_size, _ = struct.unpack_from('<HHIIIHH', data)
    if optional_size != 0:
        raise RuntimeError('expected standard COFF object without optional header')
    table_end = symbol_pointer + symbol_count * 18
    if symbol_pointer < 20 + section_count * 40 or table_end + 4 > len(data):
        raise RuntimeError('invalid COFF symbol-table bounds')
    strings = data[table_end:]
    string_size = struct.unpack_from('<I', strings, 0)[0]
    if string_size < 4 or string_size > len(strings):
        raise RuntimeError('invalid COFF string-table size')
    strings = strings[:string_size]

    sections = []
    for index in range(section_count):
        header = struct.unpack_from('<8sIIIIIIHHI', data, 20 + 40 * index)
        sections.append({
            'number': index + 1,
            'raw': header[4],
            'relocations': header[5],
            'line_numbers': header[6],
            'relocation_count': header[7],
            'line_number_count': header[8],
        })

    symbols = []
    by_index = {}
    index = 0
    while index < symbol_count:
        offset = symbol_pointer + index * 18
        record = data[offset:offset + 18]
        raw_name, value, section, typ, storage, auxiliary_count = struct.unpack('<8sIhHBB', record)
        if index + 1 + auxiliary_count > symbol_count:
            raise RuntimeError(f'COFF symbol {index} has invalid auxiliary count')
        auxiliaries = [data[offset + 18 * n:offset + 18 * (n + 1)]
                       for n in range(1, auxiliary_count + 1)]
        item = {
            'index': index,
            'record': record,
            'auxiliaries': auxiliaries,
            'name': symbol_name(raw_name, strings),
            'value': value,
            'section': section,
            'type': typ,
            'storage': storage,
            'auxiliary_count': auxiliary_count,
        }
        symbols.append(item)
        by_index[index] = item
        index += 1 + auxiliary_count
    if index != symbol_count:
        raise RuntimeError('COFF symbol table ended at an invalid index')
    return {
        'machine': machine,
        'section_count': section_count,
        'symbol_pointer': symbol_pointer,
        'symbol_count': symbol_count,
        'table_end': table_end,
        'strings': strings,
        'sections': sections,
        'symbols': symbols,
        'by_index': by_index,
    }


def normalize_typeinfo_weak_alias(data, arch):
    table = parse_coff(data)
    alias_name, fallback_name = {
        'win64': (b'??_Etype_info@@UEAAPEAXI@Z', b'??_Gtype_info@@UEAAPEAXI@Z'),
        'win32': (b'??_Etype_info@@UAEPAXI@Z', b'??_Gtype_info@@UAEPAXI@Z'),
    }[arch]
    weak_symbols = [item for item in table['symbols'] if item['storage'] == 105]
    if len(weak_symbols) != 1 or weak_symbols[0]['name'] != alias_name:
        raise RuntimeError(
            f"expected only weak alias {alias_name.decode()}, found "
            f"{[(item['index'], item['name'].decode(errors='replace')) for item in weak_symbols]}")
    alias = weak_symbols[0]
    if alias['auxiliary_count'] != 1:
        raise RuntimeError(f'{alias_name.decode()}: expected one weak-external auxiliary record')
    fallback_index, characteristics = struct.unpack('<II', alias['auxiliaries'][0][:8])
    fallback = table['by_index'].get(fallback_index)
    if (fallback is None or fallback['name'] != fallback_name or fallback['storage'] != 2
            or not (1 <= fallback['section'] <= table['section_count'])):
        raise RuntimeError(
            f'{alias_name.decode()}: default index {fallback_index} is not a same-object '
            f'defined external {fallback_name.decode()}')
    if characteristics != 1:
        raise RuntimeError(
            f'{alias_name.decode()}: expected weak characteristic 1, got {characteristics}')

    alias_relocations = []
    auxiliary_references = []
    weak_defaults = []
    line_references = []
    for section in table['sections']:
        for relocation_index in range(section['relocation_count']):
            offset, target, kind = struct.unpack_from(
                '<IIH', data, section['relocations'] + 10 * relocation_index)
            if target == alias['index']:
                alias_relocations.append({
                    'section': section['number'], 'offset': offset, 'type': kind,
                })
            if target == alias['index'] + 1:
                auxiliary_references.append(
                    f"relocation section {section['number']}+0x{offset:x}")
        for line_index in range(section['line_number_count']):
            symbol_index, line_number = struct.unpack_from(
                '<IH', data, section['line_numbers'] + 6 * line_index)
            if line_number == 0 and symbol_index == alias['index'] + 1:
                auxiliary_references.append(
                    f"line table section {section['number']} record {line_index}")
    for item in table['symbols']:
        if item['storage'] != 105 or item['auxiliary_count'] != 1:
            continue
        target_index, _ = struct.unpack('<II', item['auxiliaries'][0][:8])
        if target_index == alias['index'] + 1:
            weak_defaults.append(item['name'].decode(errors='replace'))
    if not alias_relocations:
        raise RuntimeError(f'{alias_name.decode()}: no relocation uses the weak alias')
    if auxiliary_references or weak_defaults:
        raise RuntimeError(
            f'{alias_name.decode()} auxiliary symbol index is referenced: '
            f'{auxiliary_references + weak_defaults}')

    used_names = {item['name'] for item in table['symbols']}
    dummy_name = None
    for suffix in range(1, 0x1000):
        candidate = f'.wf{suffix:04X}'.encode('ascii')
        if candidate not in used_names:
            dummy_name = candidate
            break
    if dummy_name is None:
        raise RuntimeError('could not allocate a unique COFF placeholder name')

    alias_record = struct.pack(
        '<8sIhHBB', alias['record'][:8], fallback['value'], fallback['section'],
        fallback['type'], fallback['storage'], 0)
    dummy_record = struct.pack('<8sIhHBB', dummy_name, 0, -1, 0, 3, 0)
    symbol_table = bytearray()
    for item in table['symbols']:
        if item['index'] == alias['index']:
            symbol_table += alias_record + dummy_record
        elif item['index'] == alias['index'] + 1:
            continue
        else:
            symbol_table += item['record']
            for auxiliary in item['auxiliaries']:
                symbol_table += auxiliary
    if len(symbol_table) != table['symbol_count'] * 18:
        raise RuntimeError('weak alias normalization changed symbol-table size')

    symbol_pointer = table['symbol_pointer']
    table_end = table['table_end']
    normalized = data[:symbol_pointer] + symbol_table + data[table_end:]
    after = parse_coff(normalized)
    resolved = after['by_index'].get(alias['index'])
    placeholder = after['by_index'].get(alias['index'] + 1)
    if (resolved is None or resolved['name'] != alias_name or resolved['storage'] == 105
            or resolved['auxiliary_count'] != 0 or resolved['value'] != fallback['value']
            or resolved['section'] != fallback['section'] or resolved['type'] != fallback['type']
            or placeholder is None or placeholder['name'] != dummy_name
            or placeholder['storage'] != 3 or placeholder['section'] != -1):
        raise RuntimeError('normalized symbol table failed strong-alias verification')
    if any(item['storage'] == 105 for item in after['symbols']):
        raise RuntimeError('normalized type_info object still contains a weak external')
    if normalized[:symbol_pointer] != data[:symbol_pointer]:
        raise RuntimeError('normalization changed COFF section headers, code, data, or relocations')
    if normalized[table_end:] != data[table_end:]:
        raise RuntimeError('normalization changed the COFF string table')

    return normalized, {
        'operation': 'promote-known-weak-external-to-same-object-strong-alias',
        'basis': 'COFF weak external characteristic 1 uses its TagIndex fallback without library search; the fallback is the same-object defined destructor.',
        'original_alias': {
            'name': alias_name.decode(), 'index': alias['index'],
            'value': alias['value'], 'section': alias['section'],
            'type': alias['type'], 'storage': alias['storage'],
            'auxiliary_count': alias['auxiliary_count'],
        },
        'default': {
            'name': fallback_name.decode(), 'index': fallback_index,
            'value': fallback['value'], 'section': fallback['section'],
            'type': fallback['type'], 'storage': fallback['storage'],
            'weak_characteristic': characteristics,
        },
        'normalized_alias': {
            'name': alias_name.decode(), 'index': alias['index'],
            'value': fallback['value'], 'section': fallback['section'],
            'type': fallback['type'], 'storage': fallback['storage'],
            'auxiliary_count': 0,
        },
        'replaced_auxiliary_slot': {
            'index': alias['index'] + 1, 'name': dummy_name.decode(),
            'value': 0, 'section': -1, 'type': 0, 'storage': 3,
            'relocation_or_line_references': 0,
        },
        'relocations_using_alias': alias_relocations,
        'section_and_relocation_bytes_sha256_before': sha256_bytes(data[:symbol_pointer]),
        'section_and_relocation_bytes_sha256_after': sha256_bytes(normalized[:symbol_pointer]),
        'string_table_sha256_before': sha256_bytes(data[table_end:]),
        'string_table_sha256_after': sha256_bytes(normalized[table_end:]),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--arch', choices=tuple(MACHINES), required=True)
    parser.add_argument('--libcmt', type=Path, required=True)
    parser.add_argument('--llvm-ar', type=Path, required=True)
    parser.add_argument('--build-root', type=Path, required=True)
    args = parser.parse_args()

    llvm_ar = args.llvm_ar.resolve(strict=True)
    archive = args.libcmt.resolve(strict=True)
    if not llvm_ar.is_file() or not archive.is_file():
        raise RuntimeError('llvm-ar and libcmt must be files')
    output = args.build_root.resolve()
    output.mkdir(parents=True, exist_ok=True)
    provenance_path = output / 'typeinfo-provenance.json'
    output_names = [filename for _, filename in MEMBERS] + [RAW_TYPEINFO, provenance_path.name]
    collisions = [str(output / name) for name in output_names if (output / name).exists()]
    if collisions:
        raise RuntimeError(f'refusing to overwrite existing outputs: {collisions}')

    archive_hash = sha256_file(archive)
    extracted = []
    normalization = None
    for member_basename, filename in MEMBERS:
        member = archive_member(llvm_ar, archive, member_basename)
        source_data = extract(llvm_ar, archive, member)
        if len(source_data) < 20:
            raise RuntimeError(f'{member}: extracted data is not a COFF object')
        machine = int.from_bytes(source_data[:2], 'little')
        if machine != MACHINES[args.arch]:
            raise RuntimeError(
                f'{member}: machine 0x{machine:04x} does not match {args.arch}')
        data = source_data
        item_normalization = None
        if filename == 'typeinfo.obj':
            data, item_normalization = normalize_typeinfo_weak_alias(source_data, args.arch)
            normalization = item_normalization
        extracted.append({
            'archive': str(archive),
            'archive_sha256': archive_hash,
            'member': member,
            'original_sha256': sha256_bytes(source_data),
            'output': filename,
            'output_sha256': sha256_bytes(data),
            'size': len(data),
            'machine': f'0x{machine:04x}',
            'normalization': item_normalization,
            'data': data,
            'original_data': source_data if filename == 'typeinfo.obj' else None,
        })

    for item in extracted:
        (output / item['output']).write_bytes(item.pop('data'))
        original_data = item.pop('original_data')
        if original_data is not None:
            (output / RAW_TYPEINFO).write_bytes(original_data)

    provenance = {
        'architecture': args.arch,
        'llvm_ar': str(llvm_ar),
        'llvm_ar_version': run_bytes([str(llvm_ar), '--version']).decode(errors='replace').splitlines()[0],
        'weak_alias_normalization': normalization,
        'objects': [{key: value for key, value in item.items() if key != 'normalization'}
                    for item in extracted],
    }
    provenance_path.write_text(json.dumps(provenance, indent=2) + '\n', encoding='utf-8')
    for item in extracted:
        print(f"EXTRACTED {item['member']} -> {item['output']} sha256={item['output_sha256']} size={item['size']}")
    print(f'PROVENANCE {provenance_path}')


if __name__ == '__main__':
    try:
        main()
    except Exception as exc:
        print(f'ERROR: {exc}', file=sys.stderr)
        raise SystemExit(1)
