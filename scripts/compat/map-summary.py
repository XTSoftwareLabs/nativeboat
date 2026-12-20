"""Summarizes an lld-link /MAP file: each section's size, and in the
writable data sections (.data, .bss) the bytes of each kind of item the
compiler emits for a JavaScript module: static strings (S), property
lookup caches (L) and the rest, by symbol prefix. Given the executable
too (MAP=EXE), reads the static strings' units from it and reports how
often modules repeat the same strings.

Usage: map-summary.py MAP[=EXE] [MAP[=EXE]...]
"""

import collections
import re
import struct
import sys

SECTION = re.compile(r"^\s*([0-9a-fA-F]{4}):([0-9a-fA-F]{8})\s+([0-9a-fA-F]{8})H\s+(\S+)\s+(\S+)")
SYMBOL = re.compile(r"^\s*([0-9a-fA-F]{4}):([0-9a-fA-F]{8})\s+(\S+)\s+([0-9a-fA-F]{16})")

# A static string: the header (count, length, capacity, hash; 8 bytes
# each), then its UTF-16 units; before #269 a 24-byte lookup cache came
# first.
HEADER_AT = (0, 24)


def kind(symbol):
    # Generated statics are named S<module>_<n> and L<module>_<n>, or
    # P<module>_<part>_S<n> in a module split into parts; mangled names end
    # with the item's length and name.
    # Shared strings (#270) are named for their text.
    if symbol.startswith("nbs_"):
        return "static strings"
    match = re.search(r"\d+(P\d+_\d+_([SL])\d+|([SL])\d+_\d+)(?:$|[^0-9A-Za-z_])", symbol)
    if match:
        return "static strings" if (match.group(2) or match.group(3)) == "S" else "lookup caches"
    name = re.sub(r"Cs[0-9A-Za-z]{11}_", "", symbol)
    pieces = re.findall(r"\d+([A-Za-z_][A-Za-z0-9_]*)", name)
    return "::".join(piece for piece in pieces[:3]) or symbol[:60]


def image(path):
    """The executable's bytes and a function from addresses to file offsets."""
    data = open(path, "rb").read()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count = struct.unpack_from("<H", data, pe + 6)[0]
    optional = struct.unpack_from("<H", data, pe + 20)[0]
    base = struct.unpack_from("<Q", data, pe + 24 + 24)[0]
    table = []
    for index in range(count):
        at = pe + 24 + optional + 40 * index
        size, address, raw_size, raw = struct.unpack_from("<IIII", data, at + 8)
        table.append((address, min(size, raw_size), raw))

    def offset(va):
        rva = va - base
        for address, size, raw in table:
            if address <= rva < address + size:
                return raw + rva - address
        return None

    return data, offset


def strings(found, exe):
    data, offset = image(exe)
    contents = collections.Counter()
    sizes = {}
    skipped = 0
    for va, size in found:
        at = offset(va)
        if at is None:
            skipped += 1
            continue
        for header in HEADER_AT:
            count, length, capacity = struct.unpack_from("<QQQ", data, at + header)
            # Each string fills its symbol, to its 8-byte alignment.
            if count == 0 and length == capacity and (header + 32 + 2 * length + 7) // 8 * 8 == size:
                break
        else:
            skipped += 1
            continue
        units = data[at + header + 32:at + header + 32 + 2 * length]
        contents[units] += 1
        sizes[units] = size
    total = sum(contents.values())
    total_bytes = sum(sizes[units] * n for units, n in contents.items())
    distinct_bytes = sum(sizes.values())
    print(f"  static strings read: {total} (skipped {skipped}), distinct {len(contents)}; "
          f"{total_bytes / 1048576:.1f} MB, the distinct ones {distinct_bytes / 1048576:.1f} MB")
    ranked = sorted(contents.items(), key=lambda item: -(item[1] - 1) * sizes[item[0]])
    for top in (100, 1000, 4000, 16000, 64000):
        chosen = ranked[:top]
        saved = sum((n - 1) * sizes[units] for units, n in chosen)
        covered = sum(n for _, n in chosen)
        print(f"    sharing the {top:6} most repeated: {covered:8} uses, saves {saved / 1048576:6.1f} MB")
    lengths = collections.Counter()
    for units, n in contents.items():
        lengths[min(len(units) // 2, 64) // 8 * 8] += n
    print("    uses by length (units): " + ", ".join(f"{k}+: {v}" for k, v in sorted(lengths.items())))
    shown = ", ".join(f"{units.decode('utf-16-le', 'replace')!r}x{n}" for units, n in ranked[:40])
    print(f"    most repeated: {shown}")


def summarize(argument):
    path, _, exe = argument.partition("=")
    sections = {}
    symbols = collections.defaultdict(list)
    virtual = {}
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
                index, address = int(match.group(1), 16), int(match.group(2), 16)
                symbols[index].append((address, match.group(3)))
                virtual[(index, address)] = int(match.group(4), 16)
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
        found = []
        for (address, symbol), following in zip(listed, listed[1:] + [(end, "")]):
            size = following[0] - address
            if size <= 0 or size > 64 * 1048576:
                continue
            item = kind(symbol)
            if item == "static strings":
                found.append((virtual[(index, address)], size))
            kinds[item] += size
            counts[item] += 1
        print(f"  section {index:04x} ({', '.join(sorted({part[0] for part in writable}))}): {sum(kinds.values()) / 1048576:.1f} MB in symbols")
        for item, size in kinds.most_common(25):
            print(f"    {size / 1048576:9.2f} MB {counts[item]:9d}  {item}")
        if exe and found:
            strings(found, exe)


for argument in sys.argv[1:]:
    summarize(argument)
