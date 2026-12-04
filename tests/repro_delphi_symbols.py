"""Direct COFF-to-Delphi symbol acceptance experiment; no kit transforms."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess

ROOT = Path(__file__).resolve().parents[1]
STUDIO = Path(r'C:\Program Files (x86)\Embarcadero\Studio\37.0')
MSVC = Path(r'C:\Program Files (x86)\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC\14.29.30133\bin\Hostx64')
REAL_RUST_NAMES = ['_RINvNtNtNtNtCsd9eshbB3hfz_4core5slice4sort6stable5drift4sortTRNtNtNtCs36B1dzGjNCi_12interoptopus9inventory2id6TypeIdRNtNtNtB14_4lang5types4TypeENCINvMNtCsdkPGTeTFVes_5alloc5sliceSBW_11sort_by_keyBX_NCNvMs2_NtNtB14_7pattern5guardNtB3i_4Hash20from_inventory_parts0E0EB14_', '_RINvNtNtNtNtCsd9eshbB3hfz_4core5slice4sort6stable9quicksort9quicksortTRNtNtNtCs36B1dzGjNCi_12interoptopus9inventory2id6TypeIdRNtNtNtB1d_4lang5types4TypeENCINvMNtCsdkPGTeTFVes_5alloc5sliceSB15_11sort_by_keyB16_NCNvMs2_NtNtB1d_7pattern5guardNtB3t_4Hash20from_inventory_parts0E0EB1d_', '_RINvNtNtNtNtCsd9eshbB3hfz_4core5slice4sort6stable5drift4sortTRNtNtNtCs36B1dzGjNCi_12interoptopus9inventory2id10FunctionIdRNtNtNtB14_4lang8function8FunctionENCINvMNtCsdkPGTeTFVes_5alloc5sliceSBW_11sort_by_keyBX_NCNvMs2_NtNtB14_7pattern5guardNtB3u_4Hash20from_inventory_partss_0E0EB14_', '_RINvNtNtNtCsd9eshbB3hfz_4core5slice4sort6stable14driftsort_mainTRNtNtNtCs36B1dzGjNCi_12interoptopus9inventory2id10FunctionIdRNtNtNtB17_4lang8function8FunctionENCINvMNtCsdkPGTeTFVes_5alloc5sliceSBZ_11sort_by_keyB10_NCNvMs2_NtNtB17_7pattern5guardNtB3y_4Hash20from_inventory_partss_0E0INtNtB2F_3vec3VecBZ_EEB17_', '_RINvNtNtNtCsd9eshbB3hfz_4core5slice4sort6stable14driftsort_mainTRNtNtNtCs36B1dzGjNCi_12interoptopus9inventory2id10ConstantIdRNtNtNtB17_4lang8constant8ConstantENCINvMNtCsdkPGTeTFVes_5alloc5sliceSBZ_11sort_by_keyB10_NCNvMs2_NtNtB17_7pattern5guardNtB3y_4Hash20from_inventory_partss0_0E0INtNtB2F_3vec3VecBZ_EEB17_', '_RINvNtNtNtNtCsd9eshbB3hfz_4core5slice4sort6shared9smallsort25insertion_sort_shift_leftTRNtNtNtCs36B1dzGjNCi_12interoptopus9inventory2id10ConstantIdRNtNtNtB1u_4lang8constant8ConstantENCINvMNtCsdkPGTeTFVes_5alloc5sliceSB1m_11sort_by_keyB1n_NCNvMs2_NtNtB1u_7pattern5guardNtB3W_4Hash20from_inventory_partss0_0E0EB1u_']


def coff(name, arch, *, storage=2, symbol_type=0x20, reference=True, section_name='.text'):
    machine, reloc_type = (0x8664, 4) if arch == 'win64' else (0x14c, 0x14)
    strings = bytearray(b'\0\0\0\0')

    def symbol(label, value, kind, typ):
        raw = label.encode('ascii')
        if len(raw) <= 8:
            field = raw.ljust(8, b'\0')
        else:
            field = struct.pack('<II', 0, len(strings))
            strings.extend(raw + b'\0')
        return struct.pack('<8sIhHBB', field, value, 1, typ, kind, 0)

    if reference:
        entry = bytes.fromhex('4883ec28e8000000004883c428c3') if arch == 'win64' else bytes.fromhex('e800000000c3')
        target_offset = len(entry)
        code = entry + bytes.fromhex('b82a000000c3')
        relocs = struct.pack('<IIH', 5 if arch == 'win64' else 1, 1, reloc_type)
    else:
        code = bytes.fromhex('b82a000000c3b82a000000c3')
        relocs = b''
        target_offset = 6
    symbols = symbol('probe_entry', 0, 2, 0x20) + symbol(name, target_offset, storage, symbol_type)
    struct.pack_into('<I', strings, 0, len(strings))
    header = struct.pack('<HHIIIHH', machine, 1, 0, 60 + len(code) + len(relocs), 2, 0, 0)
    section = struct.pack('<8sIIIIIIHHI', section_name.encode().ljust(8, b'\0'), 0, 0,
                          len(code), 60, 60 + len(code) if relocs else 0, 0,
                          int(reference), 0, 0x60000020)
    return header + section + code + relocs + symbols + strings


def run_case(build, case, arch):
    folder = build / arch / case['id']
    folder.mkdir(parents=True, exist_ok=True)
    name = case['name']
    obj = coff(name, arch, storage=case.get('storage', 2),
               symbol_type=case.get('type', 0x20), reference=case.get('reference', True))
    (folder / 'probe.obj').write_bytes(obj)
    declaration = "function Probe: Integer; cdecl; external name 'probe_entry';"
    if case.get('declare_target'):
        declaration += "\nfunction Target: Integer; cdecl; external name '" + name + "';"
    source = "program SymbolProbe;\n{$APPTYPE CONSOLE}\n{$L probe.obj}\n" + declaration + "\nbegin\n  Writeln(Probe);\nend.\n"
    (folder / 'SymbolProbe.dpr').write_text(source, encoding='ascii')
    command = [str(STUDIO / 'bin' / ('dcc64.exe' if arch == 'win64' else 'dcc32.exe')),
               '--no-config', '-B', '-U' + str(STUDIO / 'lib' / arch / 'release'), 'SymbolProbe.dpr']
    if case.get('map', True):
        command.insert(3, '-GD')
    proc = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=30)
    log = proc.stdout + proc.stderr
    (folder / 'compiler.txt').write_text(log, encoding='utf-8')
    runtime = None
    if proc.returncode == 0:
        run = subprocess.run([str(folder / 'SymbolProbe.exe')], cwd=folder,
                             capture_output=True, text=True, timeout=10)
        runtime = {'exit': run.returncode, 'stdout': run.stdout, 'stderr': run.stderr}
    result = {**case, 'arch': arch, 'name_bytes': len(name.encode('ascii')),
              'compiler_exit': proc.returncode, 'diagnostics': log,
              'runtime': runtime, 'object_sha256': hashlib.sha256(obj).hexdigest(),
              'command': command}
    (folder / 'result.json').write_text(json.dumps(result, indent=2), encoding='utf-8')
    ok = proc.returncode == 0 and runtime['exit'] == 0 and runtime['stdout'].strip() == '42'
    print(f"{arch} {case['id']}: {'PASS' if ok else 'REJECT'} bytes={result['name_bytes']}", flush=True)
    return result


def make_cases(phase):
    cases = []
    if phase == 'length':
        for length in [8, 64, 80, 180, 254, 255, 256, 257, 300, 512, 1024]:
            cases.append({'id': f'plain-{length}', 'name': 's' * length})
    elif phase == 'attributes':
        for length in [64, 255, 256, 300, 1024]:
            for storage in [2, 3]:
                for typ in [0, 0x20]:
                    cases.append({'id': f'attr-{length}-{storage}-{typ}', 'name': 's' * length,
                                  'storage': storage, 'type': typ})
    elif phase == 'spelling':
        records = [{'Original': name} for name in REAL_RUST_NAMES]
        originals = sorted({r['Original'] for r in records}, key=len)
        selected = [n for n in originals if len(n) > 255][:3] + originals[-3:]
        for i, name in enumerate(dict.fromkeys(selected)):
            cases.append({'id': f'real-{i}', 'name': name})
            cases.append({'id': f'plain-real-{i}', 'name': 's' * len(name)})
        for prefix in ['_R', '_ZN', '?dtor$', '$cppxdata$', '$stateUnwindMap$', '$ip2state$', 'switch.table.', '.weak.']:
            for length in [64, 256, 512]:
                cases.append({'id': f'prefix-{len(cases)}', 'name': prefix + 's' * (length-len(prefix))})
    elif phase == 'controls':
        for length in [255, 256]:
            for storage in [2, 3]:
                cases.append({'id': f'unused-{length}-{storage}', 'name': 's' * length,
                              'storage': storage, 'reference': False})
            cases.append({'id': f'no-map-{length}', 'name': 's' * length, 'map': False})
            cases.append({'id': f'declared-{length}', 'name': 's' * length, 'declare_target': True})
        records = [{'Original': name} for name in REAL_RUST_NAMES]
        name = max((r['Original'] for r in records), key=len)
        for length in [254, 255, 256, len(name)]:
            cases.append({'id': f'real-truncated-{length}', 'name': name[:length]})
    else:
        raise ValueError(phase)
    return cases


def run_msvc_controls(build):
    results = []
    for arch, machine, sub in [('win64', 'X64', 'x64'), ('win32', 'X86', 'x86')]:
        for length in [255, 256, 1024]:
            folder = build / arch / f'plain-{length}'
            command = [str(MSVC / sub / 'link.exe'), '/nologo', '/entry:probe_entry',
                       '/subsystem:console', '/nodefaultlib', f'/machine:{machine}',
                       '/safeseh:no', '/out:msvc.exe', 'probe.obj']
            proc = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=30)
            runtime = None
            if proc.returncode == 0:
                run = subprocess.run([str(folder / 'msvc.exe')], cwd=folder,
                                     capture_output=True, text=True, timeout=10)
                runtime = run.returncode
            result = {'arch': arch, 'name_bytes': length, 'command': command,
                      'compiler_exit': proc.returncode, 'diagnostics': proc.stdout + proc.stderr,
                      'runtime_exit': runtime}
            results.append(result)
            print(f'{arch} MSVC {length}: link={proc.returncode} runtime={runtime}', flush=True)
    (build / 'msvc-controls.json').write_text(json.dumps(results, indent=2), encoding='utf-8')
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--build', type=Path, default=ROOT / 'build' / 'symbol-repro')
    parser.add_argument('--phase', choices=['all', 'length', 'attributes', 'spelling', 'controls'], default='all')
    args = parser.parse_args()
    phases = ['length', 'attributes', 'spelling', 'controls'] if args.phase == 'all' else [args.phase]
    args.build.mkdir(parents=True, exist_ok=True)
    all_results = []
    for phase in phases:
        results = []
        for arch in ['win64', 'win32']:
            for case in make_cases(phase):
                results.append(run_case(args.build, case, arch))
        (args.build / (phase + '.json')).write_text(json.dumps(results, indent=2), encoding='utf-8')
        all_results.extend(results)
    mismatches = []
    for result in all_results:
        if result['name_bytes'] > 255:
            expected = result['compiler_exit'] != 0 and 'E1028' in result['diagnostics']
        else:
            run = result['runtime']
            expected = result['compiler_exit'] == 0 and run['exit'] == 0 and run['stdout'].strip() == '42'
        if not expected:
            mismatches.append((result['arch'], result['id']))
    msvc_results = run_msvc_controls(args.build) if args.phase == 'all' else []
    for result in msvc_results:
        if result['compiler_exit'] != 0 or result['runtime_exit'] != 42:
            mismatches.append(('MSVC', result['arch'], result['name_bytes']))
    summary = {'delphi_cases': len(all_results), 'msvc_cases': len(msvc_results),
               'delphi_accepted': sum(r['compiler_exit'] == 0 for r in all_results),
               'delphi_rejected': sum(r['compiler_exit'] != 0 for r in all_results),
               'mismatches': mismatches,
               'reproducer_sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest()}
    (args.build / 'summary.json').write_text(json.dumps(summary, indent=2), encoding='utf-8')
    print(json.dumps(summary), flush=True)
    if mismatches:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
