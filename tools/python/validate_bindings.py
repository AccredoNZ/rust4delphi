import re, sys
undefined = {line.split()[-1] for line in open(sys.argv[1], encoding='utf8') if line.split()}
needed = {x for x in undefined if x.startswith('__imp_')}
text = open(sys.argv[2], encoding='utf8').read()
present = set(re.findall(r'^\s*(__imp_[A-Za-z0-9_]+)\s*:\s*Pointer\s*;', text, re.M | re.I))
missing = sorted(needed - present)
print(f'undefined_imports={len(needed)} bindings={len(present)} missing={len(missing)}')
if missing: print(*missing, sep='\n')
raise SystemExit(bool(missing))
