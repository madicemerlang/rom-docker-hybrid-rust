#!/bin/bash
set -euo pipefail

BUILD_ROOT="/build_cache"
mkdir -p "${BUILD_ROOT}/bin/Release" "${BUILD_ROOT}/obj/Release"

if [ $# -gt 0 ]; then
    SERVERS=("$@")
else
    SERVERS=(SceneServer SessionServer RecordServer TeamServer GuildServer SocialServer GlobalServer TradeServer)
fi

echo "[*] Syncing C++ source into persistent ext4 build volume (${BUILD_ROOT})..."
for d in base Common Command build "${SERVERS[@]}"; do
    cp -au "/RoServercode/${d}" "${BUILD_ROOT}/"
done

# Strip -g / -g3 debug flags and fix GNU ld library order on all target makefiles
for f in "${BUILD_ROOT}"/build/libbase.make "${BUILD_ROOT}"/build/libCommon.make; do
    sed -i 's/ -g3 / /g; s/ -g / /g' "$f"
done

for srv in "${SERVERS[@]}"; do
    sed -i 's/ -g3 / /g; s/ -g / /g' "${BUILD_ROOT}/build/lib${srv}.make" "${BUILD_ROOT}/build/${srv}.make"
    sed -i "s|-lxml2 -lpthread -lmysqlclient -llog4cxx -lprotobuf -lhiredis -ljansson -ljemalloc -l${srv} -lCommon -lbase|-Wl,--start-group -l${srv} -lCommon -lbase -Wl,--end-group -lxml2 -lpthread -lmysqlclient -llog4cxx -lprotobuf -lhiredis -ljansson -ljemalloc -ldl|g" \
        "${BUILD_ROOT}/build/${srv}.make"
done

cd "${BUILD_ROOT}/build"
JOBS=6

echo "[*] Updating libbase & libCommon (-j${JOBS})..."
make -j"${JOBS}" config=release libbase libCommon

for srv in "${SERVERS[@]}"; do
    echo "[*] Building ${srv} (-j${JOBS})..."
    make -j"${JOBS}" config=release "lib${srv}"
    make -j"${JOBS}" config=release "${srv}"
    strip --strip-unneeded "${BUILD_ROOT}/bin/Release/${srv}"
    cp -f "${BUILD_ROOT}/bin/Release/${srv}" "/RoServercode/bin/Release/${srv}"
    ls -lh "/RoServercode/bin/Release/${srv}"
done

echo "[+] All ${#SERVERS[@]} optimized C++ server binaries built and installed!"
