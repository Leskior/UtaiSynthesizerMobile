#!/usr/bin/env bash
# Rebuild the native Android runtime; does not change the signing or app identity.
set -euo pipefail
: "${ORT_SRC:?Path to ONNX Runtime v1.24.3 source with dependencies}"
: "${ORT_BUILD:?Output directory (can reuse a compatible CMake cache)}"
: "${ANDROID_HOME:?Android SDK including platform android-34}"
: "${ANDROID_NDK_HOME:?Linux Android NDK r27c}"
: "${JAVA_HOME:?JDK 17}"
: "${ORT_RE2_SRC:?Directory containing RE2 2024-07-02 CMakeLists.txt}"
[[ -f "$ORT_RE2_SRC/CMakeLists.txt" && -f "$ANDROID_HOME/platforms/android-34/android.jar" ]]
export PATH="$JAVA_HOME/bin:$PATH"
"${ORT_PYTHON:-python3}" "$ORT_SRC/tools/ci_build/build.py" \
  --android --android_abi arm64-v8a --android_api 24 \
  --android_sdk_path "$ANDROID_HOME" --android_ndk_path "$ANDROID_NDK_HOME" \
  --build_dir "$ORT_BUILD" --config Release --cmake_generator Ninja \
  --parallel "${ORT_JOBS:-8}" --update --build --build_shared_lib --build_java \
  --enable_training_apis --use_xnnpack --use_nnapi \
  --path_to_protoc_exe "${ORT_PROTOC:-/usr/bin/protoc}" \
  --cmake_extra_defines ANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON "FETCHCONTENT_SOURCE_DIR_RE2=$ORT_RE2_SRC" \
  --skip_submodule_sync --skip_pip_install
sha256sum "$ORT_BUILD/Release/libonnxruntime.so" \
  "$ORT_BUILD/Release/libonnxruntime4j_jni.so" \
  "$ORT_BUILD/Release/java/build/android/outputs/aar/onnxruntime-release.aar"
