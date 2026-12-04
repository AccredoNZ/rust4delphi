import struct as s
import hashlib
import sys
from pathlib import Path

RELOCATION_OVERFLOW = 0x01000000
MAX_RELOCATIONS = 0xFFFF


def section_number(raw):
    if raw in (0xFFFF, 0xFFFE):
        return raw - 0x10000
    return raw


def string_from_table(strings, offset):
    if offset < 4 or offset >= len(strings):
        raise ValueError('invalid COFF string-table offset')
    end = strings.find(b'\0', offset)
    if end < 0:
        raise ValueError('unterminated COFF string-table entry')
    return strings[offset:end]


def symbol_name(raw, strings):
    if raw[:4] == b'\0' * 4:
        return string_from_table(strings, s.unpack_from('<I', raw, 4)[0])
    return raw.rstrip(b'\0')


def section_name(raw, strings):
    raw = raw.rstrip(b'\0')
    if raw.startswith(b'/') and raw[1:].isdigit():
        return string_from_table(strings, int(raw[1:]))
    return raw


def private_symbol_alias(name):
    if len(name) > 255:
        return b'__r' + hashlib.sha256(name).hexdigest()[:20].encode('ascii')
    return name


def symbol_aliases(objects):
    aliases = {}
    for data in objects:
        pointer, count = s.unpack_from('<II', data, 8)
        strings = data[pointer + count * 18:]
        index = 0
        while index < count:
            at = pointer + index * 18
            name = symbol_name(data[at:at + 8], strings)
            alias = private_symbol_alias(name)
            if alias != name:
                key, value = alias.decode('ascii'), name.decode('ascii')
                if key in aliases and aliases[key] != value:
                    raise ValueError('Rust symbol alias hash collision')
                aliases[key] = value
            index += 1 + data[at + 17]
    return aliases


def weak_alias_map(objects):
    aliases = {}
    definitions = set()
    for data in objects:
        machine, count, _, symptr, symcount, optional, _ = s.unpack_from('<HHIIIHH', data)
        if machine not in (0x8664, 0x014C) or optional != 0 or 20 + count * 40 > len(data):
            raise ValueError('expected a valid x86-64 or i386 COFF object')
        if symptr + symcount * 18 + 4 > len(data):
            raise ValueError('truncated COFF symbol table')
        string_start = symptr + symcount * 18
        string_size = s.unpack_from('<I', data, string_start)[0]
        if string_size < 4 or string_start + string_size > len(data):
            raise ValueError('invalid COFF string table')
        strings = data[string_start:string_start + string_size]
        rows = {}
        index = 0
        while index < symcount:
            pos = symptr + index * 18
            raw_name, value, raw_section, typ, storage, aux = s.unpack_from('<8sIHHBB', data, pos)
            rows[index] = (symbol_name(raw_name, strings), section_number(raw_section), storage, aux, value, typ)
            index += 1 + aux
        if index != symcount:
            raise ValueError('COFF auxiliary symbols exceed symbol table')
        for index, (name, section, storage, aux, _, _) in rows.items():
            if storage == 2 and section > 0:
                definitions.add(name)
            if storage != 105 or not aux:
                continue
            target, characteristics = s.unpack_from('<II', data, symptr + (index + 1) * 18)
            fallback = rows.get(target)
            if characteristics in (1, 2, 3) and fallback is not None and fallback[2] in (2, 105):
                prior = aliases.get(name)
                if prior is not None and prior != fallback[0]:
                    raise ValueError(f'conflicting COFF weak-external aliases for {name!r}')
                aliases[name] = fallback[0]

    resolved = {}
    for name in tuple(aliases):
        seen = set()
        target = name
        while target in aliases and target not in definitions:
            if target in seen:
                raise ValueError('cyclic COFF weak-external aliases')
            seen.add(target)
            target = aliases[target]
        if name not in definitions and target in definitions:
            resolved[name] = target
    return resolved


def read_relocations(data, header):
    pointer = header[5]
    count = header[7]
    overflow = bool(header[9] & RELOCATION_OVERFLOW)
    if overflow:
        if count != MAX_RELOCATIONS or not pointer:
            raise ValueError('invalid COFF relocation-overflow header')
        if pointer + 10 > len(data):
            raise ValueError('truncated COFF relocation-overflow record')
        encoded_count, symbol, kind = s.unpack_from('<IIH', data, pointer)
        if symbol or kind or encoded_count == 0:
            raise ValueError('invalid COFF relocation-overflow record')
        count = encoded_count - 1
        pointer += 10
    if count and (not pointer or pointer + count * 10 > len(data)):
        raise ValueError('COFF relocation table extends beyond object data')
    return [s.unpack_from('<IIH', data, pointer + 10 * i) for i in range(count)]


def combine_objects(objects):
    if not objects:
        raise ValueError('at least one COFF object is required')

    machine = stamp = flags = None
    sections, symbols = [], bytearray()
    strings = bytearray(4)
    section_base = symbol_base = 0
    aliases = {}
    weak_aliases = weak_alias_map(objects)
    symbol_tables = []
    definitions = {}
    definition_locations = {}
    section_bases = []
    next_section_base = 0
    for input_index, data in enumerate(objects):
        _, section_count, _, symptr, symcount, _, _ = s.unpack_from('<HHIIIHH', data)
        section_bases.append(next_section_base)
        next_section_base += section_count
        string_start = symptr + symcount * 18
        string_size = s.unpack_from('<I', data, string_start)[0]
        obj_strings = data[string_start:string_start + string_size]
        rows = {}
        index = 0
        while index < symcount:
            pos = symptr + index * 18
            raw_name, value, raw_section, typ, storage, aux = s.unpack_from('<8sIHHBB', data, pos)
            name = weak_aliases.get(symbol_name(raw_name, obj_strings), symbol_name(raw_name, obj_strings))
            section = section_number(raw_section)
            rows[index] = (name, section, storage, aux, value, typ)
            if storage == 2 and section > 0:
                linker_name = private_symbol_alias(name)
                definitions.setdefault(linker_name, []).append(symbol_base + index)
                definition_locations.setdefault(linker_name, []).append(
                    (next_section_base - section_count + section, value, typ))
            index += 1 + aux
        if index != symcount:
            raise ValueError('COFF auxiliary symbols exceed symbol table')
        symbol_tables.append(rows)
        symbol_base += symcount
    strong_definitions = {name: indexes[0] for name, indexes in definitions.items() if len(indexes) == 1}
    strong_definition_locations = {
        name: definition_locations[name][0]
        for name, indexes in definitions.items() if len(indexes) == 1
    }
    symbol_base = 0
    original_names = {row[0] for rows in symbol_tables for row in rows.values()}

    for input_index, data in enumerate(objects):
        obj_machine, section_count, obj_stamp, symptr, symcount, optional, obj_flags = s.unpack_from('<HHIIIHH', data)
        if obj_machine == 0 and section_count == 0xFFFF:
            raise ValueError('BigObj input is not supported by the task-local adapter')
        if obj_machine not in (0x8664, 0x014C) or optional != 0:
            raise ValueError('expected x86-64 or i386 COFF objects without optional headers')
        if machine is None:
            machine, stamp, flags = obj_machine, obj_stamp, obj_flags
        elif obj_machine != machine:
            raise ValueError('cannot combine COFF objects for different machines')
        if 20 + section_count * 40 > len(data):
            raise ValueError('truncated COFF section table')
        if symptr + symcount * 18 + 4 > len(data):
            raise ValueError('truncated COFF symbol table')

        string_start = symptr + symcount * 18
        string_size = s.unpack_from('<I', data, string_start)[0]
        if string_size < 4 or string_start + string_size > len(data):
            raise ValueError('invalid COFF string table')
        obj_strings = data[string_start:string_start + string_size]
        string_base = len(strings)
        strings.extend(obj_strings[4:])

        obj_headers = [list(s.unpack_from('<8sIIIIIIHHI', data, 20 + 40 * i))
                       for i in range(section_count)]
        local_text_sections = [index + 1 for index, header in enumerate(obj_headers)
                               if section_name(header[0], obj_strings).startswith(b'.text')]
        obj_section_names = [section_name(header[0], obj_strings) for header in obj_headers]
        obj_symbols = bytearray(data[symptr:symptr + symcount * 18])
        index = 0
        while index < symcount:
            pos = index * 18
            raw_name, value, raw_section, typ, storage, aux = s.unpack_from('<8sIHHBB', obj_symbols, pos)
            original_aux = aux
            old_section = section_number(raw_section)
            source_name = symbol_name(raw_name, obj_strings)
            resolved_weak_name = None
            section_is_global = False
            section = old_section
            if storage == 105 and original_aux:
                fallback_index, characteristics = s.unpack_from('<II', obj_symbols, pos + 18)
                fallback = symbol_tables[input_index].get(fallback_index)
                fallback_name = (weak_aliases.get(fallback[0], fallback[0])
                                 if fallback is not None else b'')
                fallback_key = private_symbol_alias(fallback_name)
                target = None
                if (characteristics in (1, 2, 3) and fallback is not None
                        and fallback[2] == 2 and fallback_key in strong_definitions):
                    if fallback[1] > 0:
                        target = (section_base + fallback[1], fallback[4], fallback[5])
                    else:
                        target = strong_definition_locations.get(fallback_key)
                if target is not None:
                    # Turn the weak row into a defined local alias and its aux
                    # slot into a harmless local symbol. This preserves all
                    # symbol indexes while removing an unresolved weak record.
                    local_name = b'__weak_local_' + hashlib.sha256(
                        f'{input_index}:{index}:{source_name!r}'.encode()).hexdigest()[:12].encode('ascii')
                    local_offset = len(strings)
                    strings.extend(local_name + b'\0')
                    section, value, typ = target
                    raw_section, storage, aux = section, 3, 0
                    section_is_global = True
                    resolved_weak_name = local_name
                    s.pack_into('<4sIIHHBB', obj_symbols, pos, b'\0' * 4, local_offset,
                                value, raw_section, typ, storage, 0)
                    pad_name = b'WkPad000'
                    local_pad_section = (local_text_sections[0] if local_text_sections
                                         else (fallback[1] if fallback[1] > 0 else 0))
                    pad_section = local_pad_section
                    if not pad_section:
                        raise ValueError('weak-external member has no live section for its padding symbol')
                    s.pack_into('<8sIHHBB', obj_symbols, pos + 18, pad_name, 0,
                                pad_section, 0, 3, 0)
            if section > 0 and not section_is_global:
                section += section_base
                if section > 0xFFFD:
                    raise ValueError('combined COFF section index exceeds classic COFF range')
                s.pack_into('<H', obj_symbols, pos + 12, section)
            current_name = resolved_weak_name or weak_aliases.get(source_name, source_name)
            if current_name != source_name:
                name_offset = len(strings)
                strings.extend(current_name + b'\0')
                s.pack_into('<4sI', obj_symbols, pos, b'\0' * 4, name_offset)
            elif raw_name[:4] == b'\0' * 4:
                old_offset = s.unpack_from('<I', raw_name, 4)[0]
                if old_offset < 4 or old_offset >= string_size:
                    raise ValueError('invalid COFF symbol string offset')
                new_offset = string_base + old_offset - 4
                s.pack_into('<I', obj_symbols, pos + 4, new_offset)
            alias = private_symbol_alias(current_name)
            if alias != current_name:
                if alias in original_names:
                    raise ValueError('Rust symbol alias collides with an existing symbol')
                previous = aliases.get(alias)
                if previous is not None and previous != current_name:
                    raise ValueError('Rust symbol alias hash collision')
                aliases[alias] = current_name
                alias_offset = len(strings)
                strings.extend(alias + b'\0')
                s.pack_into('<4sI', obj_symbols, pos, b'\0' * 4, alias_offset)
            if aux and storage == 105:
                target = s.unpack_from('<I', obj_symbols, pos + 18)[0]
                if target >= symcount:
                    raise ValueError('invalid COFF weak-external target index')
                s.pack_into('<I', obj_symbols, pos + 18, target + symbol_base)
            if (aux and storage == 3 and old_section > 0 and value == 0 and typ == 0
                    and current_name == obj_section_names[old_section - 1]):
                aux_pos = pos + 18
                associated = section_number(s.unpack_from('<H', obj_symbols, aux_pos + 12)[0])
                if associated > 0:
                    associated += section_base
                    if associated > 0xFFFD:
                        raise ValueError('combined associative COMDAT section index exceeds classic COFF range')
                    s.pack_into('<H', obj_symbols, aux_pos + 12, associated)
            index += 1 + aux
        if index != symcount:
            raise ValueError('COFF auxiliary symbols exceed symbol table')

        for section_index in range(section_count):
            header = obj_headers[section_index]
            raw_name = header[0].rstrip(b'\0')
            if raw_name.startswith(b'/') and raw_name[1:].isdigit():
                old_offset = int(raw_name[1:])
                if old_offset < 4 or old_offset >= string_size:
                    raise ValueError('invalid COFF section-name string offset')
                new_offset = string_base + old_offset - 4
                encoded_name = b'/' + str(new_offset).encode('ascii')
                if len(encoded_name) > 8:
                    raise ValueError('combined COFF section-name offset no longer fits its header')
                header[0] = encoded_name.ljust(8, b'\0')
            if header[4] and header[4] + header[3] > len(data):
                raise ValueError(f'truncated COFF section data for section {section_index + 1}')
            raw = data[header[4]:header[4] + header[3]] if header[4] else b''
            relocs = read_relocations(data, header)
            rebased = []
            for offset, symbol, kind in relocs:
                if symbol >= symcount:
                    raise ValueError('COFF relocation references an invalid symbol index')
                # Relocations against undefined or weak externals can be pointed
                # directly at a unique strong definition. This avoids relying on
                # weak-external resolution in older Delphi linkers.
                target_name, target_section, target_storage, *_ = symbol_tables[input_index][symbol]
                linker_name = private_symbol_alias(target_name)
                replacement = (strong_definitions.get(linker_name)
                               if target_section == 0 and target_storage in (2, 105) else None)
                rebased.append((offset, replacement if replacement is not None else symbol + symbol_base, kind))
            sections.append((header, raw, rebased))

        symbols.extend(obj_symbols)
        section_base += section_count
        symbol_base += symcount
        if section_base > 0xFFFD or symbol_base > 0xFFFFFFFF:
            raise ValueError('combined COFF object exceeds classic header limits')

    if len(strings) > 0xFFFFFFFF:
        raise ValueError('combined COFF string table exceeds 32-bit size')
    s.pack_into('<I', strings, 0, len(strings))
    output = bytearray(20 + 40 * len(sections))
    for i, (header, raw, relocs) in enumerate(sections):
        output += bytes((-len(output)) % 4)
        header[4] = len(output) if raw else 0
        output += raw
        overflow = len(relocs) >= MAX_RELOCATIONS
        if overflow and len(relocs) >= 0xFFFFFFFF:
            raise ValueError('COFF relocation count exceeds overflow encoding')
        if overflow:
            header[7] = MAX_RELOCATIONS
            header[9] |= RELOCATION_OVERFLOW
        else:
            header[7] = len(relocs)
            header[9] &= ~RELOCATION_OVERFLOW
        header[5] = len(output) if relocs or overflow else 0
        if overflow:
            output += s.pack('<IIH', len(relocs) + 1, 0, 0)
        output += b''.join(s.pack('<IIH', *reloc) for reloc in relocs)
        s.pack_into('<8sIIIIIIHHI', output, 20 + 40 * i, *header)

    symbol_pointer = len(output)
    output += symbols + strings
    s.pack_into('<HHIIIHH', output, 0, machine, len(sections), stamp, symbol_pointer,
                symbol_base, 0, flags)
    return output


def prepare(data):
    machine, count, stamp, symptr, symcount, optional, flags = s.unpack_from('<HHIIIHH', data)
    if machine == 0 and count == 0xFFFF:
        raise ValueError('BigObj input is not supported by the task-local adapter')
    if machine != 0x8664 or optional != 0:
        raise ValueError('expected an x86-64 COFF object without an optional header')
    if 20 + count * 40 > len(data):
        raise ValueError('truncated COFF section table')
    sections = []
    for i in range(count):
        h = list(s.unpack_from('<8sIIIIIIHHI', data, 20 + 40 * i))
        if h[4] and h[4] + h[3] > len(data):
            raise ValueError(f'truncated COFF section data for section {i + 1}')
        raw = data[h[4]:h[4] + h[3]] if h[4] else b''
        relocs = read_relocations(data, h)
        sections.append((h, raw, relocs))
    if symptr + symcount * 18 + 4 > len(data):
        raise ValueError('truncated COFF symbol table')
    symbols = bytearray(data[symptr:symptr + symcount * 18])
    strings = bytearray(data[symptr + symcount * 18:])
    records = sum(h[3] for h, _, _ in sections if h[0].rstrip(b'\0') == b'.pdata') // 12
    assert records > 0

    def merge(name):
        nonlocal sections
        offsets, payload, relocations, kept, remap = {}, bytearray(), [], [], {}
        max_alignment = 1
        for old, (h, raw, relocs) in enumerate(sections, 1):
            if h[0].rstrip(b'\0') != name:
                remap[old] = len(kept) + 1
                kept.append((h, raw, relocs))
                continue
            bits = (h[9] >> 20) & 15
            alignment = 1 if not bits else 1 << (bits - 1)
            max_alignment = max(max_alignment, alignment)
            payload += bytes((-len(payload)) % alignment)
            offsets[old] = len(payload)
            relocations.extend((at + len(payload), symbol, kind) for at, symbol, kind in relocs)
            payload += raw
        assert offsets
        new_section = len(kept) + 1
        i = 0
        while i < symcount:
            pos = i * 18
            raw_name, value, raw_sec, typ, storage, aux = s.unpack_from('<8sIHHBB', symbols, pos)
            current_name = symbol_name(raw_name, strings)
            sec = section_number(raw_sec)
            if sec in offsets:
                s.pack_into('<IH', symbols, pos + 8, value + offsets[sec], new_section)
                if storage == 3 and aux and current_name == name:
                    s.pack_into('<8s', symbols, pos, b'.rdata\0\0')
                    s.pack_into('<IHHIhB3s', symbols, pos + 18, len(payload), min(len(relocations), MAX_RELOCATIONS), 0, 0, 0, 0, b'\0\0\0')
            elif sec > 0:
                if sec not in remap:
                    raise ValueError(f'invalid COFF symbol section index {sec}')
                s.pack_into('<H', symbols, pos + 12, remap[sec])
                if (storage == 3 and aux
                        and current_name == section_name(sections[sec - 1][0][0], strings)):
                    associated = section_number(s.unpack_from('<H', symbols, pos + 30)[0])
                    if associated > 0:
                        if associated in offsets:
                            associated = new_section
                        elif associated in remap:
                            associated = remap[associated]
                        else:
                            raise ValueError(f'invalid associative COMDAT section index {associated}')
                        s.pack_into('<H', symbols, pos + 30, associated)
            i += 1 + aux
        kept.append(([b'.rdata\0\0', 0, 0, len(payload), 0, 0, 0, len(relocations), 0,
                      0x40000040 | (max_alignment.bit_length() << 20)], payload, relocations))
        sections = kept

    merge(b'.xdata')
    merge(b'.rdata')
    table, relocations = bytearray(b'RUSTUNWINDTABLE1'), []
    for h, raw, relocs in sections:
        if h[0].rstrip(b'\0') == b'.pdata':
            assert len(raw) % 12 == 0
            relocations.extend((at + len(table), symbol, kind) for at, symbol, kind in relocs)
            table += raw
    assert (len(table) - 16) // 12 == records
    sections.append(([b'.rdata\0\0', 0, 0, len(table), 0, 0, 0, len(relocations), 0, 0x40300040], table, relocations))
    for name, value in [('rust_unwind_start', 16), ('rust_unwind_end', len(table))]:
        offset = len(strings)
        strings += name.encode() + b'\0'
        symbols += s.pack('<IIIhHBB', 0, offset, value, len(sections), 0, 2, 0)
    s.pack_into('<I', strings, 0, len(strings))
    if len(sections) > 0x7FFF:
        raise ValueError('prepared COFF object exceeds signed 16-bit section indices')
    out = bytearray(20 + 40 * len(sections))
    for i, (h, raw, relocs) in enumerate(sections):
        out += bytes((-len(out)) % 4)
        h[4] = len(out) if raw else 0
        out += raw
        overflow = len(relocs) >= MAX_RELOCATIONS
        if overflow and len(relocs) >= 0xFFFFFFFF:
            raise ValueError('COFF relocation count exceeds overflow encoding')
        if overflow:
            h[7] = MAX_RELOCATIONS
            h[9] |= RELOCATION_OVERFLOW
        else:
            h[7] = len(relocs)
            h[9] &= ~RELOCATION_OVERFLOW
        h[5] = len(out) if relocs or overflow else 0
        if overflow:
            out += s.pack('<IIH', len(relocs) + 1, 0, 0)
        out += b''.join(s.pack('<IIH', *r) for r in relocs)
        s.pack_into('<8sIIIIIIHHI', out, 20 + 40 * i, *h)
    newptr = len(out)
    out += symbols + strings
    s.pack_into('<HHIIIHH', out, 0, machine, len(sections), stamp, newptr, symcount + 2, optional, flags)
    return out, records


def finish(data, expected):
    b = data if isinstance(data, bytearray) else bytearray(data); pe = s.unpack_from('<I', b, 60)[0]; opt = pe + 24
    assert b[pe:pe+4] == b'PE\0\0' and s.unpack_from('<H', b, opt)[0] == 0x20b
    n = s.unpack_from('<H', b, pe+6)[0]; sh = opt+s.unpack_from('<H', b, pe+20)[0]
    hs = [s.unpack_from('<8sIIIIIIHHI', b, sh+40*i) for i in range(n)]
    def raw(rva):
        for h in hs:
            if h[2] <= rva < h[2] + h[3]: return h[4] + rva - h[2]
        raise ValueError(hex(rva))
    directory = opt + 112 + 3*8; rva, size = s.unpack_from('<II', b, directory)
    existing = [s.unpack_from('<III', b, raw(rva)+i) for i in range(0, size, 12)]
    markers = []
    at = b.find(b'RUSTUNWINDTABLE1')
    while at != -1:
        markers.append(at)
        at = b.find(b'RUSTUNWINDTABLE1', at + 1)
    mapped = [at for at in markers if any(h[4] <= at < h[4]+h[3] for h in hs)]
    assert len(mapped) == 1, (markers, mapped)
    marker = mapped[0]
    rust = [s.unpack_from('<III', b, marker+16+12*i) for i in range(expected)]
    for begin, end, unwind in rust: assert begin < end; raw(begin); raw(end-1); raw(unwind)
    records = merge_exception_records(existing, rust)
    payload = b''.join(s.pack('<III', *x) for x in records)
    sa, fa = s.unpack_from('<II', b, opt+32)
    def up(x, a): return (x+a-1)//a*a
    assert sh+(n+1)*40 <= min(h[4] for h in hs if h[4])
    va = up(max(h[2]+max(h[1],h[3]) for h in hs), sa); ptr = up(len(b), fa); size = up(len(payload), fa)
    b += bytes(ptr-len(b)) + payload + bytes(size-len(payload))
    s.pack_into('<8sIIIIIIHHI', b, sh+n*40, b'.runwind',len(payload),va,size,ptr,0,0,0,0,0x40000040)
    s.pack_into('<H', b, pe+6, n+1); s.pack_into('<I', b, opt+8, s.unpack_from('<I', b, opt+8)[0] + size); s.pack_into('<I', b, opt+56, up(va+len(payload),sa)); s.pack_into('<I', b,opt+64,0); s.pack_into('<II',b,directory,va,len(payload))
    return b


def read_image(path):
    with Path(path).open('rb') as stream:
        size = stream.seek(0, 2)
        stream.seek(0)
        data = bytearray(size)
        if stream.readinto(data) != size:
            raise OSError('Incomplete EXE read')
    return data


def merge_exception_records(existing, rust):
    if len(set(existing)) != len(existing):
        raise ValueError('pre-existing exception directory contains duplicate records')
    if len(set(rust)) != len(rust):
        raise ValueError('Rust unwind table contains duplicate records')
    records = sorted(set(existing).union(rust))
    for left, right in zip(records, records[1:]):
        if left[1] > right[0]:
            raise ValueError((left, right))
    return records


if __name__ == '__main__':
    if len(sys.argv) >= 4 and sys.argv[1] == 'combine':
        args = sys.argv[2:]
        report = None
        if args[:1] == ['--symbols']:
            report, args = Path(args[1]), args[2:]
        objects = [Path(p).read_bytes() for p in args[:-1]]
        result = combine_objects(objects)
        Path(args[-1]).write_bytes(result)
        if report:
            import json
            report.write_text(json.dumps(symbol_aliases(objects), sort_keys=True) + '\n', encoding='utf-8')
        print(f'combined {len(objects)} COFF objects')
    elif len(sys.argv) == 4 and sys.argv[1] == 'object':
        result, count = prepare(Path(sys.argv[2]).read_bytes())
        Path(sys.argv[3]).write_bytes(result)
        print(count)
    elif len(sys.argv) == 5 and sys.argv[1] == 'exe':
        result = finish(read_image(sys.argv[2]), int(sys.argv[4]))
        Path(sys.argv[3]).write_bytes(result)
    else:
        raise SystemExit('usage: prepare_rust.py combine main.obj extra.obj... output.obj | object input.obj output.obj | exe input.exe output.exe count')
