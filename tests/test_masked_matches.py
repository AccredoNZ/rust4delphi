import importlib.util
import random
import unittest
from pathlib import Path
from types import SimpleNamespace


def load(name):
    path = Path(__file__).parent.parent / 'tools' / 'python' / (name + '.py')
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def reference(haystack, pattern, mask, offset):
    return (0 <= offset and offset + len(pattern) <= len(haystack)
            and all(mask[index] or haystack[offset + index] == byte
                    for index, byte in enumerate(pattern)))


class MaskedMatchesTest(unittest.TestCase):
    def test_all_searches_match_bytewise_reference(self):
        randomizer = random.Random(7281)
        modules = [load(name) for name in (
            'independent_validate', 'check_distinct_rdata_refs',
            'independent_validate_unwind',
            'check_unwind_rdata_refs')]
        for _ in range(100):
            middle = randomizer.randrange(1, 40)
            pattern = randomizer.randbytes(8 + middle + 8)
            mask = b'\0' * 8 + bytes(randomizer.randrange(2) for _ in range(middle)) + b'\0' * 8
            haystack = bytearray(randomizer.randbytes(256))
            inserted = bytearray(pattern)
            for index, marked in enumerate(mask):
                if marked:
                    inserted[index] = randomizer.randrange(256)
            haystack[80:80 + len(pattern)] = inserted
            haystack = bytes(haystack)
            expected = [offset for offset in range(len(haystack) - len(pattern) + 1)
                        if reference(haystack, pattern, mask, offset)]
            for module in modules:
                with self.subTest(module=module.__name__, middle=middle):
                    self.assertEqual(module.masked_matches(haystack, pattern, mask), expected)

    def test_both_validators_match_bytewise_reference(self):
        randomizer = random.Random(4829)
        for name in ('independent_validate', 'check_distinct_rdata_refs'):
            module = load(name)
            for _ in range(250):
                length = randomizer.randrange(1, 128)
                pattern = randomizer.randbytes(length)
                mask = bytes(randomizer.randrange(0, 2) for _ in range(length))
                haystack = randomizer.randbytes(256)
                for offset in (-1, 0, 7, 128, 256, 257):
                    with self.subTest(name=name, length=length, offset=offset):
                        self.assertEqual(
                            module.masked_match_at(haystack, pattern, mask, offset),
                            reference(haystack, pattern, mask, offset))

            pattern = b'prefix--1234567890--suffix'
            mask = b'\0' * 8 + b'\1' * 10 + b'\0' * 8
            haystack = b'_' * 9 + b'prefix--abcdefghij--suffix' + b'_' * 9
            self.assertEqual(module.masked_matches(haystack, pattern, mask), [9])
            corrupted = haystack[:9] + b'Prefix--' + haystack[17:]
            self.assertEqual(module.masked_matches(corrupted, pattern, mask), [])

    def test_unwind_masked_matches(self):
        pattern = b'prefix--1234567890--suffix'
        mask = b'\0' * 8 + b'\1' * 10 + b'\0' * 8
        haystack = b'_' * 9 + b'prefix--abcdefghij--suffix' + b'_' * 9
        corrupted = haystack[:9] + b'Prefix--' + haystack[17:]
        for name in ('independent_validate_unwind',
                     'check_unwind_rdata_refs'):
            module = load(name)
            self.assertEqual(module.masked_matches(haystack, pattern, mask), [9])
            self.assertEqual(module.masked_matches(corrupted, pattern, mask), [])

    def test_unwind_marker_location(self):
        module = load('independent_validate_unwind')
        marker = b'RUSTUNWINDTABLE1'
        record = bytes(range(12))
        image = b'outside' + marker + b'_' * 16 + marker + record + b'after'
        section = SimpleNamespace(raw=7 + len(marker) + 16,
                                  size=len(marker) + len(record))
        location, records = module.marker_records(image, [section], 1)
        self.assertEqual(location, section.raw)
        self.assertEqual(records, [module.u('<III', record)])


if __name__ == '__main__':
    unittest.main()
