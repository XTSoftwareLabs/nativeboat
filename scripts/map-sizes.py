"""Where the code of a native build goes, from its linker map.

Sizes symbols by the distance to the next one, and adds them up by crate
(the runtime's and each chunk of compiled modules), by source module
(with the build's module map) and by kind of symbol; lists the biggest.

usage: map-sizes.py --map native.map [--modules modules.txt] --out report.txt
"""

import argparse
import collections
import re

parser = argparse.ArgumentParser()
parser.add_argument("--map", required=True)
parser.add_argument("--modules")
parser.add_argument("--out", required=True)
parser.add_argument("--top", type=int, default=60)
args = parser.parse_args()

pattern = re.compile(r"^\s*([0-9a-f]{4}):([0-9a-f]{8})\s+(\S+)\s+([0-9a-f]{16})\s", re.I)
symbols = []
with open(args.map, encoding="latin-1") as file:
    for line in file:
        match = pattern.match(line)
        if match:
            symbols.append((int(match.group(4), 16), int(match.group(1), 16), match.group(3)))
symbols.sort()

sources = {}
if args.modules:
    for line in open(args.modules, encoding="utf-8", errors="replace"):
        parts = line.rstrip("\n").split(" ")
        if len(parts) >= 3:
            sources[(parts[0], parts[1])] = parts[2]

def crate_of(name):
    """The crate of a v0 or legacy mangled name, and the compiled module."""
    for match in re.finditer(r"C(?:s[0-9a-zA-Z]*_)?(\d+)([A-Za-z_])", name[:300]):
        length = int(match.group(1))
        start = match.start(2)
        crate = name[start:start + length]
        rest = name[start + length:]
        module = None
        found = re.search(r"(\d+)(m\d+)", rest[:40])
        if found and int(found.group(1)) == len(found.group(2)):
            module = found.group(2)
        return crate, module
    return "?", None


by_crate = collections.Counter()
by_group = collections.Counter()
by_module = collections.Counter()
by_section = collections.Counter()
biggest = []
for index, (address, section, name) in enumerate(symbols):
    if index + 1 < len(symbols) and symbols[index + 1][1] == section:
        size = symbols[index + 1][0] - address
    else:
        size = 0
    if size <= 0 or size > 1 << 28:
        continue
    by_section[section] += size
    crate, module = crate_of(name)
    by_crate[crate] += size
    group = re.match(r"nativeboat_(\w+?)(?:_chunk_\d+|_forwarder_\d+_\d+)?$", crate)
    by_group[group.group(1) if group else crate] += size
    if group and module:
        by_module[sources.get((group.group(1), module), f"{group.group(1)} {module}")] += size
    biggest.append((size, name))
biggest.sort(reverse=True)

total = sum(by_section.values())
with open(args.out, "w", encoding="utf-8") as out:
    def table(title, counter, limit):
        out.write(f"\n== {title}\n")
        for key, size in counter.most_common(limit):
            out.write(f"{size / 1048576:10.1f} MB {100 * size / total:5.1f}%  {key}\n")

    out.write(f"{len(symbols)} symbols, {total / 1048576:.1f} MB sized\n")
    table("Sections", by_section, 20)
    table("Crate groups", by_group, args.top)
    table("Crates", by_crate, args.top)
    table("Modules", by_module, args.top * 2)
    out.write("\n== Biggest symbols\n")
    for size, name in biggest[:args.top]:
        out.write(f"{size / 1024:10.1f} KB  {name[:240]}\n")
    # How the compiled code divides by size of function.
    buckets = collections.Counter()
    counts = collections.Counter()
    for size, _ in biggest:
        bucket = 1 << max(size - 1, 1).bit_length()
        buckets[bucket] += size
        counts[bucket] += 1
    out.write("\n== Symbol sizes (bucket: count, total)\n")
    for bucket in sorted(buckets):
        out.write(f"<= {bucket:>10}: {counts[bucket]:>9} {buckets[bucket] / 1048576:10.1f} MB\n")
print(open(args.out, encoding="utf-8").read()[:4000])
