"""Differential checks for linked panic-unwind images and corruption controls."""
import argparse
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'tools' / 'python'))
import independent_validate_unwind as metadata
import check_unwind_rdata_refs as rdata


def compare(tool, command, script, inputs, accepted, options=()):
    for prefix in ([sys.executable, str(script)], [str(tool), command]):
        result = subprocess.run([*prefix, *options, *map(str, inputs)], text=True, capture_output=True)
        if (result.returncode == 0) != accepted or 'panicked at' in result.stderr:
            raise AssertionError(f'{prefix}: {result.stdout}\n{result.stderr}')


def main():
    parser = argparse.ArgumentParser()
    for name in ('tool', 'object', 'image', 'map', 'anchor'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    scripts = Path(__file__).resolve().parent.parent / 'tools' / 'python'
    inputs = [args.object, args.image, args.map, args.anchor]
    options = ['--require-data-relocation']
    compare(args.tool, 'validate-unwind', scripts / 'independent_validate_unwind.py', inputs, True, options)
    compare(args.tool, 'validate-unwind', scripts / 'independent_validate_unwind.py', inputs, True, [*options, '--corrupt-demo'])
    result = metadata.validate(*inputs, require_data_relocation=True)
    marker, xbase, mask, directory, records, data_site = result
    data, sections, optional = metadata.pe(args.image)
    rust_first = records.index(struct.unpack_from('<III', data, marker + 16))
    pdata = directory + 12 * rust_first
    xdata = metadata.rva_to_raw(sections, xbase + next(i for i, flag in enumerate(mask) if not flag))
    handler = metadata.rva_to_raw(sections, metadata.parse_map_handler(args.map, sections))
    rsite = rdata.main(args.object, args.image, args.map)
    with tempfile.TemporaryDirectory(prefix='unwind-validator-parity-') as directory:
        directory = Path(directory)
        for label, offset in [('pdata', pdata), ('xdata', xdata), ('data-relocation', data_site), ('initialized-size', optional + 8), ('handler', handler)]:
            bad = bytearray(data)
            bad[offset] ^= 1
            candidate = directory / (label + '.exe')
            candidate.write_bytes(bad)
            compare(args.tool, 'validate-unwind', scripts / 'independent_validate_unwind.py', [args.object, candidate, args.map, args.anchor], False, options)
            print(f'PASS both reject corrupt {label}')
        bad = bytearray(data)
        bad[rsite] ^= 1
        candidate = directory / 'rdata.exe'
        candidate.write_bytes(bad)
        compare(args.tool, 'validate-unwind-rdata', scripts / 'check_unwind_rdata_refs.py', [args.object, candidate, args.map], False)
        print('PASS both reject corrupt rdata reference')
    compare(args.tool, 'validate-unwind-rdata', scripts / 'check_unwind_rdata_refs.py', [args.object, args.image, args.map], True, ['--corrupt-demo'])
    print('PASS unwind validator parity')


if __name__ == '__main__':
    main()
