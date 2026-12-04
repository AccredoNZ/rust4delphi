import argparse
import statistics
import subprocess
import sys
import time
from pathlib import Path


def elapsed(command):
    start = time.perf_counter()
    result = subprocess.run(command, capture_output=True, text=True)
    duration = (time.perf_counter() - start) * 1000
    if result.returncode:
        raise RuntimeError(f'{command[0]} failed: {result.stderr}')
    return duration


def measure(name, python_command, rust_command):
    times = {'Python': [], 'Rust': []}
    commands = {'Python': python_command, 'Rust': rust_command}
    for iteration in range(12):
        order = ('Python', 'Rust') if iteration % 2 == 0 else ('Rust', 'Python')
        for label in order:
            duration = elapsed(commands[label])
            if iteration >= 2:
                times[label].append(duration)
    python_ms = statistics.median(times['Python'])
    rust_ms = statistics.median(times['Rust'])
    print(f'{name:10} Python {python_ms:8.2f} ms  Rust {rust_ms:8.2f} ms  {python_ms / rust_ms:5.2f}x')


def main():
    parser = argparse.ArgumentParser()
    for name in ('rust_exe', 'object', 'exe', 'map', 'mapped', 'undefined', 'bindings'):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    tools = Path(__file__).resolve().parent.parent / 'tools' / 'python'
    for name, python_script, rust_command, inputs in (
        ('bindings', 'validate_bindings.py', 'validate-bindings',
         [args.undefined, args.bindings]),
        ('rdata', 'check_distinct_rdata_refs.py', 'validate-rdata',
         ['--corrupt-demo', args.object, args.exe, args.map]),
        ('metadata', 'independent_validate.py', 'validate-metadata',
         ['--corrupt-demo', args.object, args.exe, args.map, args.mapped]),
    ):
        measure(name, [sys.executable, str(tools / python_script), *map(str, inputs)],
                [str(args.rust_exe), rust_command, *map(str, inputs)])


if __name__ == '__main__':
    main()
