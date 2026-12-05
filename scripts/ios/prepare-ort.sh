#!/usr/bin/env bash
set -euo pipefail

version=1.24.3
root=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/utai-ort.XXXXXX")
package_url="https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/microsoft.ml.onnxruntime.$version.nupkg"
curl --fail --silent --show-error --location --retry 2 --connect-timeout 15 --max-time 180 \
  "$package_url" -o "$root/onnxruntime.nupkg"
library=$(python3 scripts/ios/extract-ort-device.py "$root")
lipo -verify_arch arm64 "$library"
mkdir "$root/lib"
cp "$library" "$root/lib/libutai_onnxruntime.a"
ar -t "$root/lib/libutai_onnxruntime.a" >/dev/null
printf 'UTAI_IOS_ORT_LIB_DIR=%s\n' "$root/lib" >> "$GITHUB_ENV"
