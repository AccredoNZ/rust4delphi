"""Compare Rust unwind build tools with the independent Python implementations."""
import argparse
import hashlib
import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from test_coff_compat import make_coff
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'tools' / 'python'))
import merge_xdata
import check_xdata_merge


def run(args, success=True):
    result = subprocess.run([str(x) for x in args], text=True, capture_output=True)
    if (result.returncode == 0) != success:
        raise AssertionError(f'{args}: exit={result.returncode}\n{result.stdout}\n{result.stderr}')
    if 'panicked at' in result.stderr:
        raise AssertionError(result.stderr)
    return result


def merge_case(tool, folder, source):
    original = folder / 'original.obj'
    output = folder / 'merged.obj'
    original.write_bytes(source)
    expected, details = merge_xdata.merge(source)
    details['input_sha256'] = hashlib.sha256(source).hexdigest()
    details['output_sha256'] = hashlib.sha256(expected).hexdigest()
    result = run([tool, 'merge-xdata', original, output])
    assert json.loads(result.stdout) == json.loads(json.dumps(details)), 'merge report differs'
    assert output.read_bytes() == expected, 'merged object differs from Python'
    check_xdata_merge.verify(original, output)
    run([tool, 'validate-xdata', original, output])
    for offset in (20 + 36, len(expected) - 1):
        bad = bytearray(expected)
        bad[offset] ^= 1
        output.write_bytes(bad)
        run([tool, 'validate-xdata', original, output], success=False)
    output.write_bytes(expected)
    run([tool, 'validate-xdata', '--corrupt-demo', original, output])
    original.write_bytes(source[:17])
    run([tool, 'merge-xdata', original, folder / 'invalid.obj'], success=False)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('tool', type=Path)
    parser.add_argument('--object', type=Path)
    parser.add_argument('--llvm-ar', type=Path)
    parser.add_argument('--msvc', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='rust-unwind-parity-') as directory:
        folder = Path(directory)
        aux = lambda size, count, parent=0: struct.pack('<IHHIhB3s', size, count, 0, 0, parent, 0, bytes(3))
        source = make_coff(0x14c, [
            (b'.text', b'ABCD', [], 0x60300020),
            (b'.xdata', b'abcdefgh', [(0, 0, 7)], 0x40301040),
            (b'.xdata', b'ijklmnop', [(4, 0, 7)], 0x40501040),
            (b'.bss', b'', [], 0xc0300080),
            (b'.debug', b'ZZZZ', [], 0x40301040),
        ], [
            (b'entry', 0, 1, 32, 2, []),
            (b'.xdata', 0, 2, 0, 3, [aux(8, 1)]),
            (b'.xdata', 0, 3, 0, 3, [aux(8, 1)]),
            (b'.debug', 0, 5, 0, 3, [aux(4, 0, 1)]),
        ])
        source = bytearray(source)
        struct.pack_into('<I', source, 20 + 3 * 40 + 16, 32)
        merge_case(args.tool, folder, bytes(source))
        if args.object:
            merge_case(args.tool, folder, args.object.read_bytes())
        if args.msvc and args.llvm_ar:
            for arch, target in [('win32', 'x86'), ('win64', 'x64')]:
                py, rs = folder / (arch + '-py'), folder / (arch + '-rs')
                options = ['--arch', arch, '--libcmt', args.msvc / 'lib' / target / 'libcmt.lib', '--llvm-ar', args.llvm_ar]
                run([sys.executable, Path(__file__).resolve().parent.parent / 'tools/python/extract_typeinfo.py', *options, '--build-root', py])
                run([args.tool, 'extract-typeinfo', *options, '--build-root', rs])
                for name in ['typeinfo.obj', 'typeinfo-original.obj', 'delete.obj', 'sizeddelete.obj']:
                    assert (py / name).read_bytes() == (rs / name).read_bytes(), f'{arch}/{name} differs'
                py_report = json.loads((py / 'typeinfo-provenance.json').read_text())
                rs_report = json.loads((rs / 'typeinfo-provenance.json').read_text())
                assert py_report['weak_alias_normalization'] == rs_report['weak_alias_normalization'], 'normalization evidence differs'
                for before, after in zip(py_report['objects'], rs_report['objects']):
                    for key in ['member', 'archive_sha256', 'original_sha256', 'output_sha256', 'size', 'machine']:
                        assert before[key] == after[key], f'provenance {key} differs'
                run([args.tool, 'extract-typeinfo', *options, '--build-root', rs], success=False)
                print(f'PASS {arch} CRT extraction, normalization, and overwrite rejection')
    print('PASS xdata parity and corruption rejection')


if __name__ == '__main__':
    main()
