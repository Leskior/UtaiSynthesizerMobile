# UtaiSynthesizer Mobile

Release 0.12.4.1 adds render/download progress, touch fixes, startup update checks, CPU threading controls and an Android AutoTune compatibility fix. See the [release notes](docs/releases/v0.12.4.1.md) and [performance findings and validation limits](docs/ANDROID_PERFORMANCE_2026-11-03.md).

[简体中文](README.zh-CN.md) · [Android user guide](docs/user-guide.en.md) · [License](LICENSE)

An Android singing voice synthesis and audio workstation, based on [UtaiSynthesizer](https://github.com/yasoukyoku/UtaiSynthesizer). This repository develops the Android app for **arm64-v8a**, Android 7.0 / API 24 and later.

The app combines a React / TypeScript interface, Tauri Android bridges, Rust audio processing and ONNX Runtime inference. It keeps the upstream dark navy and teal style, with portrait bottom navigation, a landscape rail, adaptive editors and touch controls.

![Android portrait editor](docs/images/android-mobile/portrait-editor.png)

## Android scope

- Piano roll, lyrics and pitch editing, multitrack audio, undo/redo, project saving and recovery.
- ONNX synthesis, RVC / SoVITS conversion, supported separation models, vocal-to-MIDI, time stretching and audio/score export paths. Device coverage varies; see the [feature audit](docs/ANDROID_PORT_AUDIT.md).
- Native Android document opening, multiple selection, Save As and directory export through the Storage Access Framework.
- Operation logs and diagnostic ZIP export from More → Logs.
- Portrait, landscape, tablet and narrow screen layouts; the UTAI logo displays the app version.

Python runtimes, local model training and operations requiring Python are excluded from the Android product. Import compatible ONNX models or complete UTAI ZIP packages. Raw PyTorch checkpoints and FAISS conversion are unsupported on the phone. Some inherited Rust types and reference scripts remain because they have not yet been fully separated from the inference code.

## Status and documentation

Download the signed **v0.12.4.1 Android ARM64 APK (25.72 MiB)** from [GitHub Releases](https://github.com/Leskior/UtaiSynthesizerMobile/releases/tag/android-v0.12.4.1). The source repository does not track APKs or private signing keys. Release artifacts and device verification are documented in [Android Release](docs/ANDROID_RELEASE.md); no app store submission is implied.

- [Chinese project overview](README.zh-CN.md)
- [Mobile layouts, screenshots and gestures](docs/ANDROID_MOBILE_UI.md)
- [Android feature audit and limitations](docs/ANDROID_PORT_AUDIT.md)
- [Current development handoff](docs/ANDROID_PORT_HANDOFF.md)
- [Build scripts and prerequisites](scripts/android/README.md)
- [Repository structure and local files](docs/REPOSITORY.md)
- [Release signing and backup](docs/ANDROID_RELEASE.md)
- [Startup update checks and GitHub routes](docs/ANDROID_UPDATES.md)
- [Local v0.12.4.1 icon fix and verification](docs/ANDROID_ICON_AND_UPDATE_2026-11-03.md)

Application startup, editing, native document selection and log ZIP export have been checked in Tencent MyApp's Android environment using ARM64 translation. Local 0.12.4.1 also passed a native ARM64 phone test: a 12-second RVC score took 24.00 seconds with cached model sessions; touch scrollbar dragging and WAV/log export worked. See the [phone measurements and limits](docs/ANDROID_PHONE_PERFORMANCE_2026-11-03.md). Long projects, other models and background/lock-screen behavior still require validation. The audit records which tests belong to earlier builds.

## Development

Frontend checks:

```sh
npm ci
npm test
npm run build
```

On the existing Windows / MSYS2 Android build workspace:

```powershell
./scripts/android/build-arm64.ps1
./scripts/android/build-arm64.ps1 -Configuration Release
```

The Android scripts currently depend on the existing local SDK/NDK, Rust and Gradle toolchains, generated Tauri Android project and native dependency caches. They are **not yet a fresh-machine bootstrap installer**. See [build prerequisites](scripts/android/README.md) before attempting an APK build. The eight versioned dictionary TSVs are build inputs; model weights, user projects and runtime caches are excluded from Git.

Debug and Release use different signing certificates. Export projects and necessary data before switching installations; uninstalling an app can delete its private data. Future Release updates must retain the same signing key.

## License and upstream

Licensed under **AGPL-3.0-only**. Upstream history and attribution are retained; see [LICENSE](LICENSE) and [third-party notices](NOTICE.md). Voice and auxiliary models have their own terms and are downloaded or imported separately. Android issues belong in [this repository](https://github.com/Leskior/UtaiSynthesizerMobile/issues).


本轮触摸遗漏修复与验证范围见 [Android 触摸审计](docs/ANDROID_TOUCH_AUDIT_2026-11-03.md)。版本规则见 [更新说明](docs/ANDROID_UPDATES.md)。
