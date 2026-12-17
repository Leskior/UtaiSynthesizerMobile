"""Check APK architecture, native dependencies and current Android adaptations.

This is a packaging check, not a substitute for running on an arm64 device.
Usage: python verify-arm64-apk.py <apk> [--repo <checkout>]
"""
import argparse
import hashlib
import io
import re
from pathlib import Path
import struct
import subprocess
import zipfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("apk", type=Path)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--ffmpeg-config", type=Path, help="Generated config_components.h from this FFmpeg build")
    parser.add_argument("--aapt2", type=Path, help="Android aapt2 for resolving optimized Release resource paths")
    args = parser.parse_args()
    jni = args.repo / "src-tauri/gen/android/app/src/main/jniLibs/arm64-v8a"
    required = {
        "libutai_lib.so", "libonnxruntime.so", "libonnxruntime4j_jni.so",
        "libffmpeg.so", "libc++_shared.so",
    }
    system_libs = {"libc.so", "libm.so", "libdl.so", "liblog.so", "libandroid.so", "libz.so"}
    with zipfile.ZipFile(args.apk) as apk:
        libs = [name for name in apk.namelist() if name.startswith("lib/") and name.endswith(".so")]
        assert libs, "APK contains no native libraries"
        assert {name.split("/")[1] for name in libs} == {"arm64-v8a"}, libs
        assert required <= {Path(name).name for name in libs}, "Missing arm64 libraries"
        assert sum(Path(name).name == "libonnxruntime.so" for name in libs) == 1, "Expected exactly one shared ORT runtime"
        packaged = {Path(name).name for name in libs}
        for name in libs:
            data = apk.read(name)
            assert data[:6] == b"\x7fELF\x02\x01", f"Not ELF64 little endian: {name}"
            assert struct.unpack_from("<H", data, 18)[0] == 183, f"Not AArch64: {name}"
            phoff = struct.unpack_from("<Q", data, 32)[0]
            phentsize, phnum = struct.unpack_from("<HH", data, 54)
            for i in range(phnum):
                entry = phoff + i * phentsize
                if struct.unpack_from("<I", data, entry)[0] == 1:  # PT_LOAD
                    alignment = struct.unpack_from("<Q", data, entry + 48)[0]
                    assert alignment >= 16384, f"Missing 16 KB page support: {name}"
            # Resolve DT_NEEDED through the ELF section table, checking APK dependency closure.
            shoff = struct.unpack_from("<Q", data, 40)[0]
            shentsize, shnum = struct.unpack_from("<HH", data, 58)
            sections = [struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize) for i in range(shnum)]
            for section in sections:
                if section[1] != 6:  # SHT_DYNAMIC
                    continue
                strings = sections[section[6]]
                strings_start = strings[4]
                for offset in range(section[4], section[4] + section[5], section[9]):
                    tag, value = struct.unpack_from("<qQ", data, offset)
                    if tag == 1:  # DT_NEEDED
                        start = strings_start + value
                        dependency = data[start:data.index(b"\0", start)].decode()
                        assert dependency in packaged | system_libs, f"Unpackaged dependency: {name} -> {dependency}"
            local = jni / Path(name).name
            if local.exists():
                assert hashlib.sha256(data).digest() == hashlib.sha256(local.read_bytes()).digest(), f"Stale library: {name}"
            print(f"AArch64 {name}: {len(data):,} bytes")
        ort = apk.read("lib/arm64-v8a/libonnxruntime.so")
        assert b"VERS_1.24.3" in ort, "Unexpected ORT API version"
        for provider in [b"XnnpackExecutionProvider", b"NnapiExecutionProvider"]:
            assert provider in ort, f"Missing Android execution provider: {provider!r}"
        app = apk.read("lib/arm64-v8a/libutai_lib.so")
        for marker in [b"export_audio_pcm_chunk_b64", b"materialize_uri", b"android_document_picker", b"android_document_info", b"export_logs", b"audio-v2", b"__UTAI_ANDROID__", b"XNNPACK -> NNAPI -> CPU"]:
            assert marker in app, f"Missing current Android adaptation: {marker!r}"
        dex = b"".join(apk.read(n) for n in apk.namelist() if re.fullmatch(r"classes\d*\.dex", n))
        assert b"isTrainingEnabled" in dex, "Missing ORT Java Training API classes"
        assert b"Lcom/utaisynthesizer/app/FilesPlugin;" in dex, "Missing native document bridge class"
        assert b"openExternalUrl" in dex, "Missing native external-link command"
        assert b"android.intent.action.VIEW" in dex, "Missing Android URL intent"
        assert b"android.intent.category.BROWSABLE" in dex, "Missing browsable URL handoff"
        assert not any("utai_train" in n or n.endswith((".py", ".pyc")) for n in apk.namelist()), "Unexpected Python payload"
        resource_paths = {}
        if "res/mipmap-mdpi-v4/ic_launcher.png" not in apk.namelist():
            assert args.aapt2, "Optimized resources require --aapt2 to verify launcher artwork"
            dump = subprocess.run([str(args.aapt2), "dump", "resources", str(args.apk)], check=True, capture_output=True, encoding="utf-8").stdout
            current = None
            for line in dump.splitlines():
                entry = re.match(r"\s+resource 0x[0-9a-f]+ (\S+)", line)
                if entry:
                    current = entry[1]
                file = re.match(r"\s+\(([^)]*)\) \(file\) (\S+)", line)
                if current and file:
                    resource_paths[(current, file[1])] = file[2]
        for density in ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"]:
            for icon in ["ic_launcher", "ic_launcher_round", "ic_launcher_foreground"]:
                resource = resource_paths.get((f"mipmap/{icon}", density), f"res/mipmap-{density}-v4/{icon}.png")
                source = args.repo / f"src-tauri/icons/android/mipmap-{density}/{icon}.png"
                packaged_icon, original_icon = apk.read(resource), source.read_bytes()
                if packaged_icon != original_icon:
                    # aapt2 may recompress PNGs in Release; require exact dimensions and RGBA pixels.
                    from PIL import Image
                    with Image.open(io.BytesIO(packaged_icon)) as actual, Image.open(io.BytesIO(original_icon)) as expected:
                        assert actual.size == expected.size and actual.convert("RGBA").tobytes() == expected.convert("RGBA").tobytes(), f"Stale launcher artwork: {resource}"
        for resource in [resource_paths.get(("mipmap/ic_launcher", "anydpi-v26"), "res/mipmap-anydpi-v26/ic_launcher.xml"), resource_paths.get(("drawable/utai_launcher_foreground", ""), "res/drawable/utai_launcher_foreground.xml")]:
            assert resource in apk.namelist(), f"Missing adaptive launcher resource: {resource}"
        print("PASS: all 15 branded launcher PNGs match source pixels; adaptive-icon resources are packaged")
        for bundle in (args.repo / "dist/assets").glob("index-*.js"):
            assert bundle.name.encode() in app, f"Stale frontend: {bundle.name}"
        ffmpeg = apk.read("lib/arm64-v8a/libffmpeg.so")
        for encoder in [b"libmp3lame", b"libvorbis", b"libopus", b"flac", b"aac"]:
            assert encoder in ffmpeg, f"Missing export encoder: {encoder!r}"
    if args.ffmpeg_config:
        config = args.ffmpeg_config.read_text()
        required = {
            "DEMUXER": "WAV FLAC MP3 AAC MOV OGG MATROSKA ASF APE WV".split(),
            "DECODER": "PCM_S16LE PCM_F32LE FLAC MP3 AAC ALAC VORBIS OPUS WMAV2 APE WAVPACK".split(),
            "MUXER": "WAV FLAC MP3 OGG OPUS MOV".split(),
            "ENCODER": "PCM_S16LE FLAC LIBMP3LAME LIBVORBIS LIBOPUS AAC".split(),
        }
        for kind, components in required.items():
            for component in components:
                assert re.search(rf"^#define CONFIG_{component}_{kind} 1$", config, re.M), f"Missing FFmpeg component: {component}_{kind}"
        print("PASS: generated FFmpeg configuration includes required demuxers, decoders, muxers and encoders")
    print("PASS: arm64 packaging, current frontend/document bridge, ORT 1.24.3 and export encoders")
    print("Device launch, rendering, playback and SAF import/export still require an arm64 runtime.")


if __name__ == "__main__":
    main()
