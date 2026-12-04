import argparse
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path

import test_coff_compat
from test_coff_compat import make_coff

import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'tools' / 'python'))
import prepare_rust


def compare_object(executable, folder, name, data):
    source = folder / f'{name}.input.obj'
    output = folder / f'{name}.rust.obj'
    source.write_bytes(data)
    expected, count = prepare_rust.prepare(data)
    result = subprocess.run([executable, 'object', source, output], capture_output=True, text=True)
    if result.returncode or result.stdout.strip() != str(count) or output.read_bytes() != expected:
        raise AssertionError(f'{name}: Rust COFF output differs: {result.stderr}')
    print(f'PASS object {name}: {len(data)} input bytes, {count} records')


def compare_exe(executable, folder, source_path, count):
    output = folder / 'host.rust.exe'
    expected = prepare_rust.finish(prepare_rust.read_image(source_path), count)
    result = subprocess.run([executable, 'exe', source_path, output, str(count)], capture_output=True, text=True)
    if result.returncode or output.read_bytes() != expected:
        raise AssertionError(f'Rust PE output differs: {result.stderr}')
    print(f'PASS exe: {Path(source_path).stat().st_size} input bytes, {count} records')
    invalid = bytearray(Path(source_path).read_bytes())
    marker = invalid.find(b'RUSTUNWINDTABLE1')
    if marker < 0:
        raise AssertionError('real PE input has no Rust unwind marker')
    invalid[marker] ^= 1
    invalid_path = folder / 'host.invalid.exe'
    invalid_path.write_bytes(invalid)
    output.unlink()
    try:
        prepare_rust.finish(invalid, count)
    except (ValueError, AssertionError, struct.error):
        pass
    else:
        raise AssertionError('Python unexpectedly accepted the invalid PE')
    result = subprocess.run([executable, 'exe', invalid_path, output, str(count)], capture_output=True, text=True)
    if result.returncode != 1 or output.exists() or 'panicked' in result.stderr:
        raise AssertionError(f'Rust did not reject the invalid PE cleanly: {result.stderr}')
    print('PASS reject missing PE marker')


def compare_combine(executable, folder, name, objects):
    sources = []
    for index, data in enumerate(objects):
        path = folder / f'{name}.{index}.obj'
        path.write_bytes(data)
        sources.append(path)
    output = folder / f'{name}.combined.obj'
    expected = prepare_rust.combine_objects(objects)
    result = subprocess.run([executable, 'combine', *sources, output], capture_output=True, text=True)
    actual = output.read_bytes() if output.exists() else b''
    if result.returncode or result.stdout.strip() != f'combined {len(objects)} COFF objects' or actual != expected:
        first = next((index for index, (left, right) in enumerate(zip(expected, actual)) if left != right), None)
        raise AssertionError(f'{name}: Rust combine differs at {first}; sizes {len(expected)}/{len(actual)}: {result.stderr}')
    aliases = folder / f'{name}.symbols.json'
    result = subprocess.run([executable, 'combine', '--symbols', aliases, *sources, output], capture_output=True, text=True)
    import json
    if result.returncode or output.read_bytes() != expected or json.loads(aliases.read_text()) != prepare_rust.symbol_aliases(objects):
        raise AssertionError(f'{name}: symbol correspondence differs: {result.stderr}')
    print(f'PASS combine {name}: {len(objects)} inputs, {len(expected)} output bytes')


def compare_rejected(executable, folder, name, mode, objects):
    sources = []
    for index, data in enumerate(objects):
        path = folder / f'{name}.{index}.input'
        path.write_bytes(data)
        sources.append(path)
    output = folder / f'{name}.output'
    if mode == 'object':
        try:
            prepare_rust.prepare(objects[0])
        except (ValueError, AssertionError, struct.error):
            pass
        else:
            raise AssertionError(f'{name}: Python unexpectedly accepted invalid object')
    else:
        try:
            prepare_rust.combine_objects(objects)
        except (ValueError, AssertionError, struct.error):
            pass
        else:
            raise AssertionError(f'{name}: Python unexpectedly accepted invalid combine')
    result = subprocess.run([executable, mode, *sources, output], capture_output=True, text=True)
    if result.returncode != 1 or output.exists() or 'panicked' in result.stderr:
        raise AssertionError(f'{name}: Rust did not reject cleanly: {result.stderr}')
    print(f'PASS reject {name}')


def cases():
    pdata = (b'.pdata', bytes(12), [], 0x40300040)
    rdata = (b'.rdata', b'R' * 4, [], 0x40300040)
    xdata = (b'.xdata', b'X' * 4, [], 0x40300040)
    yield 'minimal', make_coff(0x8664, [pdata, rdata, xdata], [])

    association = struct.pack('<IHHIHB3s', 4, 0, 0, 0, 2, 5, bytes(3))
    comdat = (b'.rdata$foo', b'C' * 4, [], 0x40300040)
    yield 'associative-comdat', make_coff(0x8664, [pdata, rdata, comdat, xdata], [
        (b'.rdata$foo', 0, 3, 0, 3, [association]),
    ])

    overflow = [(0, 0, 3)] * prepare_rust.MAX_RELOCATIONS
    yield 'relocation-overflow', make_coff(0x8664, [
        (b'.pdata', bytes(12), overflow, 0x40300040), rdata, xdata,
    ], [(b'target', 0, 1, 0x20, 2, [])])

    sections = []
    for index in range(1, 32769):
        if index == 32763:
            sections.append(pdata)
        elif index in (32764, 32765):
            sections.append(rdata)
        elif index in (32766, 32767):
            sections.append(xdata)
        else:
            sections.append((f'S{index:07}'.encode('ascii'), b'', [], 0x40000040))
    yield 'high-section-indices', make_coff(0x8664, sections, [
        (b'high_section', 0, 32768, 0x20, 2, []),
    ])


def combine_cases():
    weak_aux = struct.pack('<II10s', 0, 1, bytes(10))
    definition = make_coff(0x8664, [(b'.text', b'CODE', [], 0x60000020)], [
        (b'fallback', 0, 1, 0x20, 2, []),
        (b'weak_name', 0, 0, 0, 105, [weak_aux]),
    ])
    caller = make_coff(0x8664, [(b'.text', bytes(4), [(0, 0, 3)], 0x60000020)], [
        (b'weak_name', 0, 0, 0x20, 2, []),
    ])
    yield 'weak-external', [definition, caller]

    long_name = b'_RNv' + b'private_function_name_' * 16
    definition = make_coff(0x8664, [(b'.text$unlikely', b'CODE', [], 0x60000020)], [
        (long_name, 0, 1, 0x20, 2, []),
    ])
    caller = make_coff(0x8664, [(b'.text$unlikely', bytes(4), [(0, 0, 3)], 0x60000020)], [
        (long_name, 0, 0, 0x20, 2, []),
    ])
    yield 'long-symbol-and-section', [definition, caller]

    overflow = [(0, 0, 3)] * prepare_rust.MAX_RELOCATIONS
    yield 'relocation-overflow', [make_coff(0x8664, [
        (b'.text', bytes(4), overflow, 0x60000020),
    ], [(b'target', 0, 1, 0x20, 2, [])])]


def rejected_cases():
    yield 'truncated', 'object', [bytes(10)]
    yield 'wrong-machine', 'object', [make_coff(0x01c0, [
        (b'.pdata', bytes(12), [], 0x40300040),
    ], [])]
    association = struct.pack('<IHHIHB3s', 4, 0, 0, 0, 99, 5, bytes(3))
    yield 'bad-association', 'object', [make_coff(0x8664, [
        (b'.pdata', bytes(12), [], 0x40300040),
        (b'.rdata', b'R' * 4, [], 0x40300040),
        (b'.rdata$foo', b'C' * 4, [], 0x40300040),
        (b'.xdata', b'X' * 4, [], 0x40300040),
    ], [(b'.rdata$foo', 0, 3, 0, 3, [association])])]
    aux_a = struct.pack('<II10s', 2, 3, bytes(10))
    aux_b = struct.pack('<II10s', 0, 3, bytes(10))
    yield 'cyclic-weak-alias', 'combine', [make_coff(0x8664, [
        (b'.text', b'CODE', [], 0x60000020),
    ], [
        (b'weak_a', 0, 0, 0, 105, [aux_a]),
        (b'weak_b', 0, 0, 0, 105, [aux_b]),
    ])]


def run_existing_suite(executable):
    original_combine = prepare_rust.combine_objects
    original_prepare = prepare_rust.prepare

    def checked(mode, inputs, original):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            sources = []
            for index, data in enumerate(inputs):
                path = folder / f'{index}.obj'
                path.write_bytes(data)
                sources.append(path)
            output = folder / 'output.obj'
            try:
                expected = original()
            except (ValueError, AssertionError, struct.error):
                result = subprocess.run([executable, mode, *sources, output], capture_output=True, text=True)
                if result.returncode != 1 or output.exists() or 'panicked' in result.stderr:
                    raise AssertionError(f'Rust accepted rejected {mode} input: {result.stderr}')
                raise
            result = subprocess.run([executable, mode, *sources, output], capture_output=True, text=True)
            expected_bytes, count = expected if mode == 'object' else (expected, None)
            if result.returncode or output.read_bytes() != expected_bytes or (count is not None and result.stdout.strip() != str(count)):
                raise AssertionError(f'Rust {mode} differs from existing test input: {result.stderr}')
            return expected

    prepare_rust.combine_objects = lambda objects: checked(
        'combine', objects, lambda: original_combine(objects))
    prepare_rust.prepare = lambda data: checked(
        'object', [data], lambda: original_prepare(data))
    try:
        suite = unittest.defaultTestLoader.loadTestsFromModule(test_coff_compat)
        result = unittest.TextTestRunner(verbosity=0).run(suite)
        if not result.wasSuccessful():
            raise AssertionError('Existing COFF compatibility suite failed under differential checks')
        print(f'PASS existing COFF suite: {result.testsRun} tests with Rust differential checks')
    finally:
        prepare_rust.combine_objects = original_combine
        prepare_rust.prepare = original_prepare


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('rust_executable', type=Path)
    parser.add_argument('--object', type=Path)
    parser.add_argument('--exe', type=Path)
    parser.add_argument('--count', type=int)
    args = parser.parse_args()
    if (args.exe is None) != (args.count is None):
        parser.error('--exe and --count must be provided together')
    with tempfile.TemporaryDirectory() as directory:
        folder = Path(directory)
        for name, data in cases():
            compare_object(args.rust_executable, folder, name, data)
        for name, objects in combine_cases():
            compare_combine(args.rust_executable, folder, name, objects)
        for name, mode, objects in rejected_cases():
            compare_rejected(args.rust_executable, folder, name, mode, objects)
        run_existing_suite(args.rust_executable)
        if args.object is not None:
            compare_object(args.rust_executable, folder, 'real-zlib', args.object.read_bytes())
            compare_combine(args.rust_executable, folder, 'real-zlib', [args.object.read_bytes()])
        if args.exe is not None:
            compare_exe(args.rust_executable, folder, args.exe, args.count)


if __name__ == '__main__':
    main()
