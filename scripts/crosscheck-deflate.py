#!/usr/bin/env python3
"""Cross-check the hand-rolled Rust DEFLATE encoder against Python zlib.

Reads <dir>/<name>.orig and <dir>/<name>.deflate pairs (emitted by
tests/deflate_tests.rs when CRIMSON_CROSSCHECK_DIR is set) and asserts
that zlib raw-inflates each .deflate back to the exact original bytes.
Exits non-zero on any mismatch or if no vectors are found.
"""

import sys
import zlib
from pathlib import Path


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: crosscheck-deflate.py <vector-dir>", file=sys.stderr)
        return 2
    d = Path(sys.argv[1])
    pairs = sorted(d.glob("*.deflate"))
    if not pairs:
        print(f"no .deflate vectors found in {d}", file=sys.stderr)
        return 1
    for f in pairs:
        orig = f.with_suffix(".orig").read_bytes()
        packed = f.read_bytes()
        out = zlib.decompress(packed, wbits=-15)
        if out != orig:
            print(
                f"MISMATCH {f.name}: zlib got {len(out)} bytes, expected {len(orig)}",
                file=sys.stderr,
            )
            return 1
        print(f"ok {f.name}: {len(orig)} -> {len(packed)} bytes")
    print(f"{len(pairs)} vectors cross-checked against Python zlib")
    return 0


if __name__ == "__main__":
    sys.exit(main())
