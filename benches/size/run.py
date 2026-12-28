#!/usr/bin/env python3
"""Flash report: core size per route count, and the firmware of the examples.

    python3 benches/size/run.py [--target TRIPLE]... [--check] [--out FILE]
    python3 benches/size/run.py --firmware FILE...

--check fails when a size is over the budget in budget.json.
"""
import argparse, json, os, struct, subprocess, sys
from pathlib import Path

HERE = Path(__file__).parent
TARGETS = {
    "riscv32imc-unknown-none-elf": [],
    "riscv32imac-unknown-none-elf": [],
    "xtensa-esp32s3-none-elf": ["+esp"],
}
ROUTES = {0: [], 10: ["routes10"], 30: ["routes30"], 60: ["routes60"]}


def sections(path):
    """Name, type, flags and size of each section of a 32-bit little-endian ELF file."""
    data = Path(path).read_bytes()
    assert data[:6] == b"\x7fELF\x01\x01", f"{path} is not a 32-bit little-endian ELF file"
    (offset,) = struct.unpack_from("<I", data, 32)
    size, count, names = struct.unpack_from("<HHH", data, 46)
    rows = [struct.unpack_from("<10I", data, offset + i * size) for i in range(count)]
    base = rows[names][4]
    for r in rows:
        name = data[base + r[0] : data.index(b"\0", base + r[0])].decode()
        yield name, r[1], r[2], r[5]


def flash(path):
    """Bytes of allocated sections that have contents: code, constants, initialized data."""
    return sum(size for _, kind, flags, size in sections(path) if flags & 2 and kind != 8)


def static_ram(path):
    """Zeroed and initialized statics, without the stack."""
    return sum(
        size
        for name, _, flags, size in sections(path)
        if flags & 2 and name.split(".")[1:2] in (["bss"], ["data"], ["dram2_uninit"])
    )


def core_sizes(target):
    row = {}
    for count, features in ROUTES.items():
        cmd = ["cargo", *TARGETS[target], "build", "--quiet", "--release", "--target", target]
        cmd += ["--features", ",".join(features)] if features else []
        subprocess.run(cmd, cwd=HERE, check=True)
        out = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target"))
        row[count] = flash(out / target / "release" / "perilune-size")
    return row


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", action="append", choices=TARGETS)
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--out")
    ap.add_argument("--firmware", nargs="*")
    args = ap.parse_args()

    if args.firmware is not None:
        print("| Firmware | Flash, bytes | Static RAM, bytes |\n| --- | --- | --- |")
        for f in args.firmware:
            print(f"| {'/'.join(Path(f).parts[-3:])} | {flash(f):,} | {static_ram(f):,} |")
        return

    report = {t: core_sizes(t) for t in args.target or ["riscv32imc-unknown-none-elf"]}
    print("| Target | " + " | ".join(f"{n} routes" for n in ROUTES) + " | Per route, 10 to 60 |")
    print("| --- |" + " --- |" * (len(ROUTES) + 1))
    for t, row in report.items():
        slope = (row[60] - row[10]) / 50
        print(f"| {t} | " + " | ".join(f"{v:,}" for v in row.values()) + f" | {slope:.0f} |")
    if args.out:
        Path(args.out).write_text(json.dumps(report, indent=2) + "\n")
    if args.check:
        budget = json.loads((HERE / "budget.json").read_text())
        over = [
            f"{t} with {n} routes: {row[n]:,} bytes, budget {budget[t][str(n)]:,}"
            for t, row in report.items()
            for n in row
            if row[n] > budget[t][str(n)]
        ]
        if over:
            sys.exit("Over budget:\n" + "\n".join(over))


main()
