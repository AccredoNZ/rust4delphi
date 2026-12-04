import argparse
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run(command):
    start = time.perf_counter()
    result = subprocess.run(command, capture_output=True, text=True)
    duration = (time.perf_counter() - start) * 1000
    if result.returncode:
        raise RuntimeError(f'{command[0]} failed: {result.stderr}')
    return duration, result.stdout.strip()


def measure(name, python, rust, python_tool, source, count, folder):
    outputs = {label: folder / f'{name}.{label}.output' for label in ('python', 'rust')}
    commands = {
        'python': [python, python_tool, name, source, outputs['python']],
        'rust': [rust, name, source, outputs['rust']],
    }
    if name == 'exe':
        for command in commands.values():
            command.append(str(count))
    times = {'python': [], 'rust': []}
    for iteration in range(12):
        order = ('python', 'rust') if iteration % 2 == 0 else ('rust', 'python')
        for label in order:
            duration, text = run(commands[label])
            if name == 'object' and text != str(count):
                raise AssertionError(f'{label} produced the wrong pdata count: {text}')
            if iteration >= 2:
                times[label].append(duration)
        if outputs['python'].read_bytes() != outputs['rust'].read_bytes():
            raise AssertionError(f'{name} output differs')
    python_ms = statistics.median(times['python'])
    rust_ms = statistics.median(times['rust'])
    print(f'{name:7} Python {python_ms:7.2f} ms  Rust {rust_ms:7.2f} ms  {python_ms / rust_ms:4.2f}x')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('rust_executable', type=Path)
    parser.add_argument('object', type=Path)
    parser.add_argument('exe', type=Path)
    parser.add_argument('count', type=int)
    args = parser.parse_args()
    python_tool = Path(__file__).resolve().parent.parent / 'tools' / 'python' / 'prepare_rust.py'
    with tempfile.TemporaryDirectory() as directory:
        folder = Path(directory)
        for name, source in [('combine', args.object), ('object', args.object), ('exe', args.exe)]:
            measure(name, sys.executable, str(args.rust_executable), str(python_tool),
                    str(source), args.count, folder)


if __name__ == '__main__':
    main()
