"""Summarizes an lld-link /MAP file: each section's size, and in the
writable data sections (.data, .bss) the bytes of each kind of item the
compiler emits for a JavaScript module: static strings (S), property
lookup caches (L) and the rest, by symbol prefix.

Usage: map-summary.py MAP [MAP...]
"""

import collections
import re
import sys

SECTION = re.compile(r"^\s*([0-9a-fA-F]{4}):([0-9a-fA-F]{8})\s+([0-9a-fA-F]{8})H\s+(\S+)\s+(\S+)")
SYMBOL = re.compile(r"^\s*([0-9a-fA-F]{4}):([0-9a-fA-F]{8})\s+(\S+)\s+([0-9a-fA-F]{16})")


def kind(symbol):
    # Generated statics are named S<module>_<n> and L<module>_<n>, or
    # P<module>_<part>_S<n> in a module split into parts; mangled names end
    # with the item's length and name.
    match = re.search(r"\d+(P\d+_\d+_([SL])\d+|([SL])\d+_\d+)(?:$|[^0-9A-Za-z_])", symbol)
    if match:
        return "static strings" if (match.group(2) or match.group(3)) == "S" else "lookup caches"
    name = re.sub(r"Cs[0-9A-Za-z]{11}_", "", symbol)
    pieces = re.findall(r"\d+([A-Za-z_][A-Za-z0-9_]*)", name)
    return "::".join(piece for piece in pieces[:3]) or symbol[:60]


def summarize(path):
    sections = {}
    symbols = collections.defaultdict(list)
    with open(path, encoding="utf-8", errors="replace") as lines:
        for line in lines:
            match = SECTION.match(line)
            if match and match.group(5) in ("CODE", "DATA"):
                index = int(match.group(1), 16)
                name = match.group(4)
                start, length = int(match.group(2), 16), int(match.group(3), 16)
                sections.setdefault(index, []).append((name, start, length))
                continue
            match = SYMBOL.match(line)
            if match:
                symbols[int(match.group(1), 16)].append((int(match.group(2), 16), match.group(3)))
    print(f"== {path}")
    totals = collections.Counter()
    for index, parts in sections.items():
        for name, _, length in parts:
            totals[name] += length
    for name, length in totals.most_common():
        print(f"  {name:12} {length / 1048576:9.1f} MB")
    for index, parts in sorted(sections.items()):
        writable = [part for part in parts if part[0].startswith((".data", ".bss"))]
        if not writable:
            continue
        end = max(start + length for _, start, length in parts)
        listed = sorted(symbols.get(index, []))
        kinds = collections.Counter()
        counts = collections.Counter()
        for (address, symbol), following in zip(listed, listed[1:] + [(end, "")]):
            size = following[0] - address
            if size <= 0 or size > 64 * 1048576:
                continue
            item = kind(symbol)
            kinds[item] += size
            counts[item] += 1
        print(f"  section {index:04x} ({', '.join(sorted({part[0] for part in writable}))}): {sum(kinds.values()) / 1048576:.1f} MB in symbols")
        for item, size in kinds.most_common(25):
            print(f"    {size / 1048576:9.2f} MB {counts[item]:9d}  {item}")


for argument in sys.argv[1:]:
    summarize(argument)
