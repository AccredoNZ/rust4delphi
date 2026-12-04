"""Check that captured Rust frame PCs are the two actual call return sites."""
import re
import sys
from pathlib import Path

def read_log(path):
    data = Path(path).read_bytes()
    if data.startswith((b'\xff\xfe', b'\xfe\xff')):
        return data.decode('utf-16')
    return data.decode('utf-8', errors='replace')

disasm, probe = (read_log(path) for path in sys.argv[1:3])

def block(symbol):
    match = re.search(rf'<{re.escape(symbol)}>:(.*?)(?=\n\nDisassembly|\Z)', disasm, re.S)
    assert match, f'missing {symbol} disassembly block'
    return match.group(1)

def return_after(symbol, call):
    match = re.search(r'^\s*([0-9a-f]+):.*?' + call, block(symbol), re.M)
    assert match, f'missing expected call in {symbol}'
    address = int(match.group(1), 16)
    line = match.group(0)
    byte_text = line.split(':', 1)[1].split('\t', 1)[0]
    size = len(re.findall(r'\b[0-9a-f]{2}\b', byte_text))
    assert size, f'cannot decode {symbol} call width'
    return address + size

inner = return_after('rust_stack_inner', r'callq\s+\*%rax')
outer = return_after('rust_stack_outer', r'callq\s+0x')
line = next((item for item in probe.splitlines() if item.startswith('Static unwind stack walk passed:')), None)
assert line, 'probe did not report a passed stack walk'
numbers = dict(re.findall(r'(pc_rva|start_rva)=([0-9A-Fa-f]+)', line))
assert set(numbers) == {'pc_rva', 'start_rva'}, f'cannot parse probe PC/start fields: {line}'
# The probe prints inner then outer fields with the same labels, so parse in order.
pairs = re.findall(r'pc_rva=([0-9A-Fa-f]+)\s+start_rva=([0-9A-Fa-f]+)', line)
assert len(pairs) == 2, f'cannot parse both frame pairs: {line}'
deltas = [int(pc) - int(start) for pc, start in pairs]
assert deltas == [inner, outer], f'captured return offsets {deltas} != disassembly [{inner}, {outer}]'
print(f'OK inner_return=0x{inner:x} outer_return=0x{outer:x}')
