"""Build and verify native bound-PDB Delphi/Rust stacks on both Windows targets."""
import argparse
import json
from pathlib import Path
import shutil
import struct
import subprocess

ROOT = Path(__file__).resolve().parents[1]
DEBUGGERS = Path(r'C:\Program Files (x86)\Windows Kits\10\Debuggers')


def run(command, log, timeout):
    result = subprocess.run(list(map(str, command)), cwd=ROOT, capture_output=True,
                            text=True, timeout=timeout)
    output = result.stdout + result.stderr
    log.write_text(output, encoding='utf-8')
    if result.returncode:
        raise AssertionError(f'{command[0]} exited {result.returncode}; see {log}')
    return output


def codeview(data):
    pe = struct.unpack_from('<I', data, 60)[0]
    optional = pe + 24
    magic = struct.unpack_from('<H', data, optional)[0]
    directory = optional + (112 if magic == 0x20b else 96)
    rva, size = struct.unpack_from('<II', data, directory + 6 * 8)
    assert rva and size == 28, 'missing bound debug directory'
    count = struct.unpack_from('<H', data, pe + 6)[0]
    sections = optional + struct.unpack_from('<H', data, pe + 20)[0]
    for index in range(count):
        at = sections + index * 40
        virtual_size, address, raw_size, raw = struct.unpack_from('<IIII', data, at + 8)
        if address <= rva < address + max(virtual_size, raw_size):
            debug = raw + rva - address
            assert struct.unpack_from('<I', data, debug + 12)[0] == 2
            record = struct.unpack_from('<I', data, debug + 24)[0]
            assert data[record:record + 4] == b'RSDS'
            return record
    raise AssertionError('debug directory is not mapped')


def capture(exe, folder, debugger, label):
    script = folder / f'{label}.cdb'
    script.write_text('lmvm MixedHost\nsxe -c ".echo ===MIXED_STACK===;k 20;'
                      'lmvm MixedHost;.echo ===END_MIXED_STACK===;gc" bpe\ng\n', encoding='ascii')
    output = run([debugger, '-o', '-G', '-y', folder, '-cf', script, exe, '--debug'],
                 folder / f'{label}.log', 45)
    assert 'MIXED_STACK_PASS' in output, 'application did not finish successfully'
    frames = output.split('===MIXED_STACK===')[-1].split('===END_MIXED_STACK===')[0]
    assert 'Child' in frames, 'no live stack capture'
    return output, frames


def check(arch, tool, converter):
    folder = ROOT / 'build' / 'mixed-stack' / arch
    folder.mkdir(parents=True, exist_ok=True)
    command = ['pwsh', '-NoProfile', '-File', ROOT / 'build.ps1', '-Arch', arch,
               '-CrateManifest', ROOT / 'tests/mixed-stack/Cargo.toml',
               '-DelphiProject', ROOT / 'tests/mixed-stack/MixedHost.dpr',
               '-EntrySymbol', 'rust_mixed_entry', '-Tool', tool, '-DebugSymbols',
               '-BuildRoot', folder]
    if converter is not None:
        command.extend(['-Map2Pdb', converter])
    run(command, folder / 'build-proof.log', 180)
    exe = folder / ('MixedHost-linked.exe' if arch == 'win64' else 'MixedHost.exe')
    normal = run([exe], folder / 'normal.log', 10)
    assert normal.strip() == 'MIXED_STACK_PASS'
    data = exe.read_bytes()
    cv = codeview(data)
    pdb_name = data[cv + 24:data.index(0, cv + 24)].decode('utf-8')
    assert Path(pdb_name).resolve() == exe.with_suffix('.pdb').resolve()
    rows = json.loads(exe.with_suffix('.symbols.json').read_text(encoding='utf-8-sig'))
    for row in rows:
        if row['Linked'] != row['Original']:
            assert len(row['Original'].encode('utf-8')) > 255, row
    wanted = [row for row in rows if 'compression_pipeline::rust_' in row['Display']]
    assert len(wanted) == 2
    assert all(len(row['Original'].encode('utf-8')) > 255 for row in wanted)
    debugger = DEBUGGERS / ('x64' if arch == 'win64' else 'x86') / 'cdb.exe'
    output, frames = capture(exe, folder, debugger, 'bound-stack')
    assert '(pdb symbols)' in output and str(exe.with_suffix('.pdb')).lower() in output.lower()
    for row in wanted:
        assert row['Display'] in frames, row['Display']
        assert row['Linked'] not in frames
    positions = [frames.index(name) for name in
                 ('!DelphiCallback', '::rust_generic_frame::<', '::rust_outer_frame::<', '!DelphiCaller')]
    assert positions == sorted(positions), frames
    control = folder / 'mismatch-control'
    control.mkdir(exist_ok=True)
    mutant = bytearray(data)
    mutant[cv + 4] ^= 1
    bad_exe = control / exe.name
    bad_exe.write_bytes(mutant)
    shutil.copy2(exe.with_suffix('.pdb'), bad_exe.with_suffix('.pdb'))
    bad_output, bad_frames = capture(bad_exe, control, debugger, 'mismatched-pdb')
    assert not any(row['Display'] in bad_frames for row in wanted), 'mismatched PDB was accepted'
    assert '(pdb symbols)' not in bad_output, 'control loaded a mismatched PDB'
    summary = {'architecture': arch, 'tool': tool, 'bound_pdb': pdb_name,
               'long_rust_names': wanted, 'ordered_mixed_stack': True,
               'mismatched_pdb_rejected': True}
    (folder / 'proof.json').write_text(json.dumps(summary, indent=2), encoding='utf-8')
    print(f'PASS {arch}: bound PDB; full long Rust names; Delphi/Rust frame order; mismatched-PDB control', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--map2pdb')
    parser.add_argument('--tool', choices=['Python', 'Rust'], default='Rust')
    args = parser.parse_args()
    converter = None
    if args.map2pdb:
        located = shutil.which(args.map2pdb)
        if located is None:
            parser.error('map2pdb executable not found: ' + args.map2pdb)
        converter = Path(located).resolve()
    for arch in ('win32', 'win64'):
        check(arch, args.tool, converter)


if __name__ == '__main__':
    main()
