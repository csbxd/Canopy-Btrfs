#!/usr/bin/env python3
"""Compare actual DWARF sizes and original member offsets in two ARM64 objects.
Usage: python3 experimental/layout.py baseline.o candidate.o
This checks a handful of relevant types. It is not a full ABI/KMI certification.
"""
from pathlib import Path
import json
import sys
from elftools.elf.elffile import ELFFile

TARGETS = {"bio", "fscrypt_operations", "blk_crypto_key", "blk_crypto_config", "bio_crypt_ctx"}

def number(die, key, default=None):
    attr = die.attributes.get("DW_AT_" + key)
    return attr.value if attr is not None else default

def typename(die):
    value = number(die, "name")
    return value.decode() if value is not None else None

def members(die, start=0):
    for m in die.iter_children():
        if m.tag != "DW_TAG_member":
            continue
        name = typename(m)
        if "DW_AT_data_bit_offset" in m.attributes:
            first_bit = start + number(m, "data_bit_offset")
        else:
            first_bit = start + 8 * number(m, "data_member_location", 0)
        if name:
            yield name, {"first_bit": first_bit, "bitfield_width": number(m, "bit_size")}
        elif "DW_AT_type" in m.attributes:
            nested = m.get_DIE_from_attribute("DW_AT_type")
            if nested.tag in ("DW_TAG_structure_type", "DW_TAG_union_type"):
                yield from members(nested, first_bit)

def inspect(path):
    result = {}
    with Path(path).open("rb") as fh:
        elf = ELFFile(fh)
        if not elf.has_dwarf_info() or elf.header.e_machine != "EM_AARCH64":
            raise ValueError("Expected an ARM64 object with DWARF")
        for unit in elf.get_dwarf_info().iter_CUs():
            for die in unit.iter_DIEs():
                if die.tag != "DW_TAG_structure_type" or not number(die, "byte_size"):
                    continue
                key = typename(die)
                if key in TARGETS:
                    item = {"size": number(die, "byte_size"), "fields": dict(members(die))}
                    if key in result and item != result[key]:
                        raise ValueError(f"Conflicting types for {key}")
                    result[key] = item
    if result.keys() != TARGETS:
        raise ValueError(f"Missing types {TARGETS - result.keys()}")
    return result

if __name__ == "__main__":
    a, b = map(inspect, sys.argv[1:3])
    output = {}
    for key in sorted(a):
        prev, now = a[key]["fields"], b[key]["fields"]
        changed = {f: [prev[f], now.get(f)] for f in prev if prev[f] != now.get(f)}
        output[key] = {
            "before_bytes": a[key]["size"],
            "after_bytes": b[key]["size"],
            "original_fields_checked": len(prev),
            "offset_or_bitfield_changes": changed,
            "added_fields": {f: now[f] for f in sorted(now.keys() - prev.keys())},
        }
    print(json.dumps(output, indent=2))
    sys.exit(int(any(v["before_bytes"] != v["after_bytes"] or v["offset_or_bitfield_changes"]
                     for v in output.values())))
