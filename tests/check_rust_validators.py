import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'tools' / 'python'))
import check_distinct_rdata_refs
import independent_validate


def run(command, accepted):
    result = subprocess.run(command, capture_output=True, text=True)
    if (result.returncode == 0) != accepted:
        raise AssertionError(f'{command[0]} returned {result.returncode}: {result.stdout}\n{result.stderr}')


def compare(name, python_script, rust_exe, rust_command, args, accepted):
    run([sys.executable, str(python_script), *map(str, args)], accepted)
    run([str(rust_exe), rust_command, *map(str, args)], accepted)
    print(f'PASS {name}: both {"accepted" if accepted else "rejected"}')


def main():
    parser = argparse.ArgumentParser()
    for name in ('rust_exe', 'object', 'exe', 'map', 'mapped', 'undefined', 'bindings'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    tools = Path(__file__).resolve().parent.parent / 'tools' / 'python'
    with tempfile.TemporaryDirectory() as temporary:
        temporary = Path(temporary)
        metadata_args = [args.object, args.exe, args.map, args.mapped]
        rdata_args = [args.object, args.exe, args.map]
        compare('bindings', tools / 'validate_bindings.py', args.rust_exe,
                'validate-bindings', [args.undefined, args.bindings], True)
        compare('rdata', tools / 'check_distinct_rdata_refs.py', args.rust_exe,
                'validate-rdata', rdata_args, True)
        compare('metadata', tools / 'independent_validate.py', args.rust_exe,
                'validate-metadata', metadata_args, True)

        lines = args.bindings.read_text().splitlines(keepends=True)
        missing = next(line for line in lines if line.lstrip().startswith('__imp_'))
        missing_name = missing.strip().split(':', 1)[0]
        bad_bindings = temporary / 'bad-bindings.inc'
        bad_bindings.write_text(''.join(line for line in lines
                                        if line.strip().split(':', 1)[0] != missing_name))
        compare('missing binding', tools / 'validate_bindings.py', args.rust_exe,
                'validate-bindings', [args.undefined, bad_bindings], False)

        reference = bytearray(args.exe.read_bytes())
        marker, xbase, xmask, directory, records = independent_validate.validate(*metadata_args)
        rust_first = records.index(independent_validate.u('<III', reference, marker + 16))
        pdata = bytearray(reference)
        pdata[directory + 12 * rust_first] ^= 1
        bad_pdata = temporary / 'bad-pdata.exe'
        bad_pdata.write_bytes(pdata)
        compare('corrupt pdata', tools / 'independent_validate.py', args.rust_exe,
                'validate-metadata', [args.object, bad_pdata, args.map, args.mapped], False)

        fixed = next(index for index, marked in enumerate(xmask) if not marked)
        _, pe_sections, _ = independent_validate.pe_bytes(reference)
        xdata = bytearray(reference)
        xdata[independent_validate.rva_to_raw(pe_sections, xbase + fixed)] ^= 1
        bad_xdata = temporary / 'bad-xdata.exe'
        bad_xdata.write_bytes(xdata)
        compare('corrupt xdata', tools / 'independent_validate.py', args.rust_exe,
                'validate-metadata', [args.object, bad_xdata, args.map, args.mapped], False)

        handler_rva = independent_validate.parse_map_handler(args.map, pe_sections,
                                                              '__CxxFrameHandler3')
        handler = bytearray(reference)
        handler[independent_validate.rva_to_raw(pe_sections, handler_rva)] ^= 1
        bad_handler = temporary / 'bad-handler.exe'
        bad_handler.write_bytes(handler)
        compare('corrupt handler thunk', tools / 'independent_validate.py', args.rust_exe,
                'validate-metadata', [args.object, bad_handler, args.map, args.mapped], False)

        initialized = bytearray(reference)
        pe_offset = independent_validate.u('<I', initialized, 0x3c)[0]
        initialized[pe_offset + 24 + 8] ^= 1
        bad_initialized = temporary / 'bad-initialized-size.exe'
        bad_initialized.write_bytes(initialized)
        compare('corrupt initialized size', tools / 'independent_validate.py', args.rust_exe,
                'validate-metadata', [args.object, bad_initialized, args.map, args.mapped], False)

        site = check_distinct_rdata_refs.main(args.object, args.exe, args.map)
        bad_rdata = bytearray(reference)
        bad_rdata[site] ^= 1
        bad_rdata_exe = temporary / 'bad-rdata.exe'
        bad_rdata_exe.write_bytes(bad_rdata)
        compare('corrupt rdata reference', tools / 'check_distinct_rdata_refs.py', args.rust_exe,
                'validate-rdata', [args.object, bad_rdata_exe, args.map], False)


if __name__ == '__main__':
    main()
