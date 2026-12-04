import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'tools' / 'python'))

import check_distinct_rdata_refs as rdata
import independent_validate as metadata
import prepare_rust as prepare


def make_coff(machine, sections, symbols):
    strings = bytearray(4)

    def string_offset(value):
        offset = len(strings)
        strings.extend(value + b'\0')
        return offset

    headers = []
    payload = bytearray(20 + 40 * len(sections))
    for name, raw, relocs, flags in sections:
        if len(name) <= 8:
            encoded_name = name.ljust(8, b'\0')
        else:
            offset = string_offset(name)
            encoded_name = b'/' + str(offset).encode('ascii')
            if len(encoded_name) > 8:
                raise ValueError('test section name does not fit COFF header')
            encoded_name = encoded_name.ljust(8, b'\0')
        raw_pointer = len(payload) if raw else 0
        payload.extend(raw)
        reloc_pointer = len(payload) if relocs else 0
        overflow = len(relocs) >= prepare.MAX_RELOCATIONS
        if overflow:
            payload.extend(struct.pack('<IIH', len(relocs) + 1, 0, 0))
        payload.extend(b''.join(struct.pack('<IIH', *reloc) for reloc in relocs))
        headers.append((encoded_name, 0, 0, len(raw), raw_pointer, reloc_pointer,
                        0, prepare.MAX_RELOCATIONS if overflow else len(relocs), 0,
                        flags | (prepare.RELOCATION_OVERFLOW if overflow else 0)))

    symbol_rows = bytearray()
    symbol_index = 0
    for name, value, section, typ, storage, aux_rows in symbols:
        if len(name) <= 8:
            encoded_name = name.ljust(8, b'\0')
        else:
            encoded_name = bytes(4) + struct.pack('<I', string_offset(name))
        symbol_rows.extend(struct.pack('<8sIHHBB', encoded_name, value, section,
                                       typ, storage, len(aux_rows)))
        symbol_rows.extend(b''.join(aux_rows))
        symbol_index += 1 + len(aux_rows)

    for index, header in enumerate(headers):
        struct.pack_into('<8sIIIIIIHHI', payload, 20 + 40 * index, *header)
    symbol_pointer = len(payload)
    payload.extend(symbol_rows)
    struct.pack_into('<I', strings, 0, len(strings))
    payload.extend(strings)
    struct.pack_into('<HHIIIHH', payload, 0, machine, len(sections), 0,
                     symbol_pointer, symbol_index, 0, 0)
    return bytes(payload)


def read_symbols(data):
    _, section_count, _, symbol_pointer, symbol_count, _, _ = struct.unpack_from('<HHIIIHH', data)
    strings_at = symbol_pointer + symbol_count * 18
    string_size = struct.unpack_from('<I', data, strings_at)[0]
    strings = data[strings_at:strings_at + string_size]
    symbols = {}
    index = 0
    while index < symbol_count:
        raw, value, section, typ, storage, aux = struct.unpack_from(
            '<8sIHHBB', data, symbol_pointer + index * 18)
        name = (strings[struct.unpack_from('<I', raw, 4)[0]:].split(b'\0', 1)[0]
                if raw[:4] == bytes(4) else raw.rstrip(b'\0'))
        symbols[index] = (name, value, section, typ, storage, aux)
        index += 1 + aux
    assert index == symbol_count
    return section_count, symbols


class CoffCompatibilityTests(unittest.TestCase):
    def test_combine_weak_external_for_x64_and_i386(self):
        for machine in (0x8664, 0x014C):
            with self.subTest(machine=hex(machine)):
                cases = (
                    (b'weak_name', b'fallback', 1),
                    (b'??_Etype_info@@UAEPAXI@Z', b'??_Gtype_info@@UAEPAXI@Z', 1),
                    (b'___floattidf', b'.weak.___floattidf.default', 3),
                )
                for weak_name, fallback_name, characteristics in cases:
                    with self.subTest(weak_name=weak_name):
                        weak_aux = struct.pack('<II10s', 0, characteristics, bytes(10))
                        fallback = make_coff(machine, [
                            (b'.text', b'\x90\x90\x90\x90', [], 0x60000020),
                        ], [
                            (fallback_name, 0, 1, 0x20, 2, []),
                            (weak_name, 0, 0, 0, 105, [weak_aux]),
                        ])
                        caller = make_coff(machine, [
                            (b'.text', b'\0\0\0\0', [(0, 0, 3)], 0x60000020),
                        ], [
                            (weak_name, 0, 0, 0x20, 2, []),
                        ])
                        combined = prepare.combine_objects([fallback, caller])
                        self.assertEqual(combined, prepare.combine_objects([fallback, caller]))
                        section_count, symbols = read_symbols(combined)
                        self.assertFalse([row for row in symbols.values() if row[4] == 105])
                        fallback_index = next(index for index, row in symbols.items()
                                              if row[0] == fallback_name and row[4] == 2 and row[2] > 0)
                        headers = [struct.unpack_from('<8sIIIIIIHHI', combined, 20 + 40 * i)
                                   for i in range(section_count)]
                        relocations = prepare.read_relocations(combined, headers[1])
                        self.assertEqual([(0, fallback_index, 3)], relocations)
                        pad = next(row for row in symbols.values() if row[0] == b'WkPad000')
                        self.assertEqual(headers[symbols[fallback_index][2] - 1][0].rstrip(b'\0'),
                                         headers[pad[2] - 1][0].rstrip(b'\0'))

    def test_duplicate_strong_fallback_is_not_fabricated(self):
        weak_name, fallback_name = b'??_Etype_info@@UAEPAXI@Z', b'??_Gtype_info@@UAEPAXI@Z'
        weak_aux = struct.pack('<II10s', 0, 1, bytes(10))
        fallback = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
            (fallback_name, 0, 1, 0x20, 2, []),
            (weak_name, 0, 0, 0, 105, [weak_aux]),
        ])
        duplicate = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
            (fallback_name, 0, 1, 0x20, 2, []),
        ])
        caller = make_coff(0x8664, [(b'.text', bytes(4), [(0, 0, 3)], 0x60000020)], [
            (weak_name, 0, 0, 0x20, 2, []),
        ])
        combined = prepare.combine_objects([fallback, duplicate, caller])
        section_count, symbols = read_symbols(combined)
        self.assertTrue(any(row[0] == fallback_name and row[4] == 105 for row in symbols.values()))
        self.assertFalse(any(row[0] == b'WkPad000' for row in symbols.values()))
        fallback_indices = [index for index, row in symbols.items()
                            if row[0] == fallback_name and row[4] == 2 and row[2] > 0]
        self.assertEqual(2, len(fallback_indices))
        headers = [struct.unpack_from('<8sIIIIIIHHI', combined, 20 + 40 * i)
                   for i in range(section_count)]
        relocations = prepare.read_relocations(combined, headers[2])
        self.assertNotIn(relocations[0][1], fallback_indices)

    def test_weak_fallback_defined_in_another_member_is_resolved(self):
        weak_name, fallback_name = b'weak_x', b'fallback_x'
        weak_aux = struct.pack('<II10s', 0, 1, bytes(10))
        weak_member = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
            (fallback_name, 0, 0, 0x20, 2, []),
            (weak_name, 0, 0, 0, 105, [weak_aux]),
        ])
        definition_member = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
            (fallback_name, 0, 1, 0x20, 2, []),
        ])
        caller = make_coff(0x8664, [(b'.text', bytes(4), [(0, 0, 3)], 0x60000020)], [
            (weak_name, 0, 0, 0x20, 2, []),
        ])
        combined = prepare.combine_objects([weak_member, definition_member, caller])
        section_count, symbols = read_symbols(combined)
        self.assertFalse([row for row in symbols.values() if row[4] == 105])
        definition_index = next(index for index, row in symbols.items()
                                if row[0] == fallback_name and row[2] == 2 and row[4] == 2)
        headers = [struct.unpack_from('<8sIIIIIIHHI', combined, 20 + 40 * i)
                   for i in range(section_count)]
        self.assertEqual([(0, definition_index, 3)],
                         prepare.read_relocations(combined, headers[2]))
        weak_alias = next(row for row in symbols.values()
                          if row[0].startswith(b'__weak_local_'))
        self.assertEqual(2, weak_alias[2])
        pad = next(row for row in symbols.values() if row[0] == b'WkPad000')
        self.assertEqual(b'.text', headers[pad[2] - 1][0].rstrip(b'\0'))

    def test_strong_definition_beats_weak_alias_and_pad_section_is_rebased(self):
        weak_name, fallback_name = b'weak_A', b'fallback_B'
        weak_aux = struct.pack('<II10s', 0, 1, bytes(10))
        prefix = make_coff(0x8664, [(b'.text', b'PFX!', [], 0x60000020)], [])
        weak_member = make_coff(0x8664, [(b'.text', b'WEAK', [], 0x60000020)], [
            (fallback_name, 0, 0, 0x20, 2, []),
            (weak_name, 0, 0, 0, 105, [weak_aux]),
        ])
        definitions = make_coff(0x8664, [
            (b'.text', b'AAAA', [], 0x60000020),
            (b'.text', b'BBBB', [], 0x60000020),
        ], [
            (weak_name, 0, 1, 0x20, 2, []),
            (fallback_name, 0, 2, 0x20, 2, []),
        ])
        caller = make_coff(0x8664, [(b'.text', bytes(4), [(0, 0, 3)], 0x60000020)], [
            (weak_name, 0, 0, 0x20, 2, []),
        ])
        combined = prepare.combine_objects([prefix, weak_member, definitions, caller])
        section_count, symbols = read_symbols(combined)
        strong_a = next(index for index, row in symbols.items()
                        if row[0] == weak_name and row[2] > 0 and row[4] == 2)
        self.assertEqual(weak_name, symbols[strong_a][0])
        strong_b = next(index for index, row in symbols.items()
                        if row[0] == fallback_name and row[2] > 0 and row[4] == 2)
        headers = [struct.unpack_from('<8sIIIIIIHHI', combined, 20 + 40 * i)
                   for i in range(section_count)]
        self.assertEqual([(0, strong_a, 3)], prepare.read_relocations(combined, headers[4]))
        self.assertEqual(4, symbols[strong_b][2])
        pad = next(row for row in symbols.values() if row[0] == b'WkPad000')
        self.assertEqual(2, pad[2])
        self.assertEqual(b'.text', headers[pad[2] - 1][0].rstrip(b'\0'))

    def test_weak_alias_chain_stops_at_strong_intermediate(self):
        weak_a, strong_b, fallback_c = b'weak_A', b'strong_B', b'fallback_C'
        weak_a_aux = struct.pack('<II10s', 3, 1, bytes(10))
        weak_b_aux = struct.pack('<II10s', 0, 1, bytes(10))
        aliases = make_coff(0x8664, [(b'.text', b'WEAK', [], 0x60000020)], [
            (fallback_c, 0, 0, 0x20, 2, []),
            (weak_a, 0, 0, 0, 105, [weak_a_aux]),
            (strong_b, 0, 0, 0, 105, [weak_b_aux]),
        ])
        definitions = make_coff(0x8664, [
            (b'.text', b'BBBB', [], 0x60000020),
            (b'.text', b'CCCC', [], 0x60000020),
        ], [
            (strong_b, 0, 1, 0x20, 2, []),
            (fallback_c, 0, 2, 0x20, 2, []),
        ])
        self.assertEqual({weak_a: strong_b},
                         prepare.weak_alias_map([aliases, definitions]))

    def test_weak_alias_cycles_and_wrong_architecture_fail(self):
        aux_a = struct.pack('<II10s', 2, 3, bytes(10))
        aux_b = struct.pack('<II10s', 0, 3, bytes(10))
        cyclic = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
            (b'weak_a', 0, 0, 0, 105, [aux_a]),
            (b'weak_b', 0, 0, 0, 105, [aux_b]),
        ])
        with self.assertRaisesRegex(ValueError, 'cyclic COFF weak-external aliases'):
            prepare.combine_objects([cyclic])
        unsupported = make_coff(0x01C0, [(b'.text', b'CODE', [], 0x60000020)], [])
        with self.assertRaisesRegex(ValueError, 'x86-64 or i386'):
            prepare.combine_objects([unsupported])

    def test_aliases_only_names_over_255_bytes(self):
        for prefix in (b'_RNv', b'_ZN', b'switch.table.', b'?dtor$',
                       b'$cppxdata$', b'public_api_', b'__imp_'):
            for length in (80, 180, 254, 255, 256, 512):
                name = prefix + b'c' * (length - len(prefix))
                alias = prepare.private_symbol_alias(name)
                if length <= 255:
                    self.assertEqual(name, alias)
                else:
                    self.assertEqual(23, len(alias))
                    self.assertEqual({alias.decode(): name.decode()}, prepare.symbol_aliases([
                        make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)],
                                  [(name, 0, 1, 0x20, 2, [])])]))
                obj = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)],
                                [(name, 0, 1, 0x20, 2, [])])
                _, rows = read_symbols(prepare.combine_objects([obj]))
                self.assertEqual(alias, rows[0][0])

    def test_alias_collision_with_existing_symbol_is_rejected(self):
        name = b'_RNv' + b'c' * 252
        alias = prepare.private_symbol_alias(name)
        obj = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
            (name, 0, 1, 0x20, 2, []), (alias, 1, 1, 0x20, 2, []),
        ])
        with self.assertRaisesRegex(ValueError, 'collides with an existing symbol'):
            prepare.combine_objects([obj])

    def test_combine_rebases_long_section_and_symbol_names(self):
        long_name = b'_RNv' + b'private_function_name_' * 16
        definition = make_coff(0x8664, [
            (b'.text$unlikely', b'CODE', [], 0x60000020),
        ], [(long_name, 0, 1, 0x20, 2, [])])
        caller = make_coff(0x8664, [
            (b'.text$unlikely', bytes(4), [(0, 0, 3)], 0x60000020),
        ], [(long_name, 0, 0, 0x20, 2, [])])
        combined = prepare.combine_objects([definition, caller])
        section_count, symbols = read_symbols(combined)
        strings_at = (struct.unpack_from('<I', combined, 8)[0]
                      + struct.unpack_from('<I', combined, 12)[0] * 18)
        strings_size = struct.unpack_from('<I', combined, strings_at)[0]
        strings = combined[strings_at:strings_at + strings_size]
        section_names = [prepare.section_name(struct.unpack_from(
            '<8sIIIIIIHHI', combined, 20 + 40 * index)[0], strings)
            for index in range(section_count)]
        self.assertEqual([b'.text$unlikely', b'.text$unlikely'], section_names)
        alias = prepare.private_symbol_alias(long_name)
        def_index = next(index for index, row in symbols.items()
                         if row[0] == alias and row[2] > 0 and row[4] == 2)
        header = struct.unpack_from('<8sIIIIIIHHI', combined, 20 + 40)
        self.assertEqual([(0, def_index, 3)], prepare.read_relocations(combined, header))

    def test_relocation_overflow_round_trips(self):
        relocations = [(0, 0, 3)] * prepare.MAX_RELOCATIONS
        obj = make_coff(0x8664, [(b'.text', b'\0\0\0\0', relocations, 0x60000020)],
                        [(b'target', 0, 1, 0x20, 2, [])])
        _, section_count, _, _, _, _, _ = struct.unpack_from('<HHIIIHH', obj)
        header = struct.unpack_from('<8sIIIIIIHHI', obj, 20)
        decoded = prepare.read_relocations(obj, header)
        self.assertEqual(prepare.MAX_RELOCATIONS, len(decoded))
        combined = prepare.combine_objects([obj])
        combined_header = struct.unpack_from('<8sIIIIIIHHI', combined, 20)
        self.assertTrue(combined_header[9] & prepare.RELOCATION_OVERFLOW)
        self.assertEqual(prepare.MAX_RELOCATIONS,
                         len(prepare.read_relocations(combined, combined_header)))

    def test_high_section_indices_survive_prepare_and_both_readers(self):
        sections = []
        for index in range(1, 32769):
            if index == 32763:
                sections.append((b'.pdata', bytes(12), [], 0x40300040))
            elif index in (32764, 32765):
                sections.append((b'.rdata', b'R' * 4, [], 0x40300040))
            elif index in (32766, 32767):
                sections.append((b'.xdata', b'X' * 4, [], 0x40300040))
            else:
                sections.append((f'S{index:07}'.encode('ascii'), b'', [], 0x40000040))
        obj = make_coff(0x8664, sections, [
            (b'high_section', 0, 32768, 0x20, 2, []),
        ])
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / 'high-section.obj'
            path.write_bytes(obj)
            _, validator_sections, validator_symbols = metadata.coff(path)
            _, rdata_sections, rdata_symbols = rdata.read_coff(path)
        self.assertEqual(32768, validator_symbols[0][2])
        self.assertEqual(32768, rdata_symbols[0][2])
        self.assertEqual(32768, len(validator_sections))
        self.assertEqual(32768, len(rdata_sections))
        prepared, count = prepare.prepare(obj)
        self.assertEqual(1, count)
        prepared_count, prepared_symbols = read_symbols(prepared)
        self.assertLessEqual(prepared_count, 0x7FFF)
        self.assertEqual(0x8664, struct.unpack_from('<H', prepared)[0])
        self.assertLessEqual(prepared_symbols[0][2], 0x7FFF)

    def test_associative_comdat_maps_to_merged_parent_and_rejects_bad_index(self):
        association = struct.pack('<IHHIHB3s', 4, 0, 0, 0, 2, 5, bytes(3))
        pdata = (b'.pdata', bytes(12), [], 0x40300040)
        rdata = (b'.rdata', b'R' * 4, [], 0x40300040)
        xdata = (b'.xdata', b'X' * 4, [], 0x40300040)
        comdat = (b'.rdata$foo', b'C' * 4, [], 0x40300040)
        obj = make_coff(0x8664, [pdata, rdata, comdat, xdata], [
            (b'.rdata$foo', 0, 3, 0, 3, [bytes(association)]),
        ])
        prepared, _ = prepare.prepare(obj)
        _, section_count, _, symbol_pointer, symbol_count, _, _ = struct.unpack_from(
            '<HHIIIHH', prepared)
        strings_at = symbol_pointer + symbol_count * 18
        strings = prepared[strings_at:strings_at + struct.unpack_from('<I', prepared, strings_at)[0]]
        index = 0
        associated = None
        while index < symbol_count:
            raw, _, section, _, storage, aux = struct.unpack_from(
                '<8sIHHBB', prepared, symbol_pointer + index * 18)
            name = (strings[struct.unpack_from('<I', raw, 4)[0]:].split(b'\0', 1)[0]
                    if raw[:4] == bytes(4) else raw.rstrip(b'\0'))
            if name == b'.rdata$foo' and storage == 3 and aux:
                associated = struct.unpack_from('<H', prepared,
                                                symbol_pointer + (index + 1) * 18 + 12)[0]
                self.assertEqual(b'.rdata$foo', prepare.section_name(struct.unpack_from(
                    '<8sIIIIIIHHI', prepared, 20 + 40 * (section - 1))[0], strings))
            index += 1 + aux
        self.assertEqual(3, associated)

        invalid_aux = bytearray(association)
        struct.pack_into('<H', invalid_aux, 12, 99)
        invalid = make_coff(0x8664, [pdata, rdata, comdat, xdata], [
            (b'.rdata$foo', 0, 3, 0, 3, [bytes(invalid_aux)]),
        ])
        with self.assertRaisesRegex(ValueError, 'invalid associative COMDAT section index'):
            prepare.prepare(invalid)

    def test_exception_union_deduplicates_only_cross_table_matches(self):
        identical = (10, 20, 30)
        records = prepare.merge_exception_records([identical, (30, 40, 50)],
                                                  [identical, (50, 60, 70)])
        self.assertEqual([identical, (30, 40, 50), (50, 60, 70)], records)
        with self.assertRaisesRegex(ValueError, 'pre-existing exception directory'):
            prepare.merge_exception_records([identical, identical], [])
        with self.assertRaisesRegex(ValueError, 'Rust unwind table'):
            prepare.merge_exception_records([], [identical, identical])
        with self.assertRaises(ValueError):
            prepare.merge_exception_records([(10, 30, 1)], [(20, 40, 2)])

    def test_map_suffix_lookup_self_test(self):
        metadata.self_test_map_symbol_addresses()


if __name__ == '__main__':
    unittest.main()
