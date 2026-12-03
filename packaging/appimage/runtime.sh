#!/bin/sh
# Build upstream's Type 2 runtime with the host FUSE library. Its official static
# binary also embeds libfuse. Only the MIT runtime and BSD squashfuse are bundled.
set -eu
work=$1
notices=$2
cd "$work"
revision=fedfad51acc2860b2916a1eef32ba4a500ff31ef
curl --fail --location --silent --show-error --retry 3 \
  "https://codeload.github.com/AppImage/type2-runtime/tar.gz/$revision" -o runtime.tar.gz
curl --fail --location --silent --show-error --retry 3 \
  https://codeload.github.com/vasi/squashfuse/tar.gz/refs/tags/0.5.2 -o squashfuse.tar.gz
sha256sum --check <<'HASHES'
e27ea3c837e9c660e1a9a2993b673ae93bbb53077330efba8654031e302d4e8e  runtime.tar.gz
db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3  squashfuse.tar.gz
HASHES
tar -xf runtime.tar.gz
tar -xf squashfuse.tar.gz
sqfs="$work/squashfuse-0.5.2"
cd "$sqfs"
./autogen.sh
./configure --disable-shared --without-lzo --without-lz4 --without-xz --without-zlib
make -j"$(nproc)" libsquashfuse.la libsquashfuse_ll.la
mkdir -p "$work/include"
ln -s "$sqfs" "$work/include/squashfuse"
cd "$work/type2-runtime-$revision/src/runtime"
# Keep the ELF sections used for the offset, signature and AppImage marker.
cc -Os -std=gnu99 -D_FILE_OFFSET_BITS=64 "-DGIT_COMMIT=\"$revision\"" \
  -I"$work/include" -I"$sqfs" $(pkg-config --cflags fuse3) \
  -T data_sections.ld -Wl,--gc-sections -ffunction-sections -fdata-sections \
  runtime.c "$sqfs/.libs/libsquashfuse_ll.a" "$sqfs/.libs/libsquashfuse.a" \
  $(pkg-config --libs fuse3 libzstd) -o "$work/runtime"
strip "$work/runtime"
printf 'AI\002' | dd of="$work/runtime" bs=1 seek=8 count=3 conv=notrunc status=none
install -Dm644 "$sqfs/LICENSE" "$notices/squashfuse.txt"
install -Dm644 "$work/type2-runtime-$revision/LICENSE" "$notices/type2-runtime.txt"
