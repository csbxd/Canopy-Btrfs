"""Check KMI symbol presence, versions, namespaces and export types, not layout/behaviour."""
from pathlib import Path
import sys
def symbols(path):
    d = {}
    for line in Path(path).read_text().splitlines():
        crc, name, provider, *rest = line.split()
        if name in d:
            raise ValueError(f"Duplicate export {name}")
        d[name] = (int(crc, 16), *rest)
    if not d:
        raise ValueError("Empty symbol set")
    return d
if __name__ == '__main__':
    a,b = map(symbols,sys.argv[1:3])
    lost,added = a.keys()-b.keys(), b.keys()-a.keys()
    changed = {k for k in a.keys() & b.keys() if a[k]!=b[k]}
    print(f"baseline={len(a)} candidate={len(b)} missing={len(lost)} changed={len(changed)} added={len(added)}")
    for k in sorted(lost|added|changed):
        print(k,a.get(k),b.get(k))
    sys.exit(1 if lost or changed else 0)
