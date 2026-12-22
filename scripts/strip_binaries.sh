#!/bin/sh
# Strips unneeded DWARF debug symbols (-g3) from the 20 C++ Release server binaries.
# Shrinks server/bin/Release from ~3.56 GB down to ~650-800 MB (saving ~2.8 GB disk & page cache).
#
# Run inside a Linux container (e.g. debian:12-slim with binutils):
#   docker run --rm -v "${PWD}/server/bin/Release:/target" debian:12-slim sh -c "apt-get update && apt-get install -y binutils && /target/../../../scripts/strip_binaries.sh /target"
# Or via compose helper:
#   docker run --rm -v "${PWD}/server/bin/Release:/target" -v "${PWD}/scripts/strip_binaries.sh:/strip.sh:ro" debian:12-slim sh -c "apt-get update -qq && apt-get install -y -qq binutils >/dev/null && sh /strip.sh /target"

set -e

TARGET_DIR="${1:-/RoServercode/bin/Release}"

if [ ! -d "$TARGET_DIR" ]; then
    echo "[!] Directory not found: $TARGET_DIR"
    exit 1
fi

if ! command -v strip >/dev/null 2>&1; then
    echo "[!] 'strip' (binutils) is not installed."
    exit 1
fi

echo "[*] Measuring size BEFORE stripping..."
du -sh "$TARGET_DIR"

TOTAL_STRIPPED=0
for bin in "$TARGET_DIR"/*Server "$TARGET_DIR"/Robots; do
    if [ -f "$bin" ] && [ -x "$bin" ]; then
        before=$(stat -c%s "$bin" 2>/dev/null || wc -c < "$bin")
        if file "$bin" 2>/dev/null | grep -q "not stripped" || [ "$before" -gt 50000000 ]; then
            echo "  -> Stripping $(basename "$bin") ($((before / 1048576)) MB)..."
            strip --strip-unneeded "$bin" || true
            after=$(stat -c%s "$bin" 2>/dev/null || wc -c < "$bin")
            echo "     Done: $((after / 1048576)) MB (saved $(((before - after) / 1048576)) MB)"
            TOTAL_STRIPPED=$((TOTAL_STRIPPED + 1))
        else
            echo "  -> Skipping $(basename "$bin") (already stripped: $((before / 1048576)) MB)"
        fi
    fi
done

echo "[*] Measuring size AFTER stripping ($TOTAL_STRIPPED binaries processed)..."
du -sh "$TARGET_DIR"
echo "[+] Complete."
