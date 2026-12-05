#!/usr/bin/env bash
set -euo pipefail

root=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/utai-ort.XXXXXX")
# Same device build and checksum published by the locked ort-sys 2.0.0-rc.12 crate.
url='https://cdn.pyke.io/0/pyke:ort-rs/ms@1.24.2/aarch64-apple-ios.tar.lzma2'
sha256=ace020d895f8280333206ea8af8bd6daba8a6bdb83c298986a0fdc1e0e3f57f0
archive="$root/onnxruntime.tar.lzma2"
curl --fail --show-error --location --retry 2 --connect-timeout 15 --max-time 120 \
  "$url" -o "$archive"
printf '%s  %s\n' "$sha256" "$archive" | shasum -a 256 -c
python3 - "$archive" "$root" <<'PY'
import lzma
import sys
import tarfile
from pathlib import Path

archive, root = map(Path, sys.argv[1:])
with lzma.open(archive, format=lzma.FORMAT_RAW,
               filters=[{"id": lzma.FILTER_LZMA2, "dict_size": 1 << 26}]) as decoded:
    with tarfile.open(fileobj=decoded, mode="r|") as tar:
        for member in tar:
            if member.isfile() and Path(member.name).name == "libonnxruntime.a":
                with tar.extractfile(member) as source, (root / "onnxruntime-device").open("wb") as target:
                    import shutil
                    shutil.copyfileobj(source, target)
                break
        else:
            raise SystemExit("Device archive does not contain libonnxruntime.a")
PY
library="$root/onnxruntime-device"
lipo "$library" -verify_arch arm64
ar -t "$library" >/dev/null
# The Xcode build phase gets its own environment from Tauri.
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
mkdir -p "$repo/src-tauri/.ios-native"
cp "$library" "$repo/src-tauri/.ios-native/libutai_onnxruntime.a"
