#!/usr/bin/env bash
set -euo pipefail

version=1.24.3
root=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/utai-ort.XXXXXX")
curl --fail --silent --show-error --location --retry 3 \
  "https://download.onnxruntime.ai/pod-archive-onnxruntime-c-$version.zip" \
  -o "$root/onnxruntime.zip"
unzip -q "$root/onnxruntime.zip" -d "$root"
framework=$(find "$root" -type d -name onnxruntime.xcframework -print -quit)
test -n "$framework"
library="$framework/ios-arm64/onnxruntime.framework/onnxruntime"
test -f "$library"
lipo -verify_arch arm64 "$library"
mkdir "$root/lib"
cp "$library" "$root/lib/libutai_onnxruntime.a"
ar -t "$root/lib/libutai_onnxruntime.a" >/dev/null
printf 'UTAI_IOS_ORT_LIB_DIR=%s\n' "$root/lib" >> "$GITHUB_ENV"
