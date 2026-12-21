# UtaiSynthesizerMobile Android user guide

[简体中文](user-guide.zh-CN.md) · [Project overview](../README.md)

## Install and get models

Download the Android ARM64 APK from [GitHub Releases](https://github.com/Leskior/UtaiSynthesizerMobile/releases). Use Android 7.0 or later. Export projects and models before switching between APKs signed with different keys: uninstalling the app may remove its private files.

In Settings, choose a download source and install the auxiliary assets needed for your workflow. Voice models are not bundled. Prefer a complete UTAI model ZIP, or select the ONNX file and its JSON/NPY companions together. Use preconverted ONNX models; the Android app does not convert PyTorch checkpoints or build FAISS indexes.

## Arrange and edit

Create a track and add a clip in Arrange. Double-tap a clip to open its editor under the arrangement; MIDI clips open the piano roll by default. Use the editor controls to switch views where available. Use the hand tool to navigate and pinch-zoom, and the pen to add notes. See [mobile layouts and gestures](ANDROID_MOBILE_UI.md) for more detail; some screenshots are from earlier builds.

Open, save and export through the Android document picker. Choose **Save As** if the original document is read-only or inaccessible. Avoid forcibly stopping the app while saving to a document provider.

## Train and troubleshoot

Experimental native RVC v2 training needs Android 8.0 or later. The current profile is single-speaker, 40 kHz, 768 features, batch size 1. Download the training assets from the app, choose dry vocals you have permission to use, and preprocess before training. To save a checkpoint, stop from the training screen and wait for confirmation. See the [feature audit](ANDROID_PORT_AUDIT.md) for tested limits.

Export a diagnostic ZIP from **More → Logs** when reporting a reproducible issue. Legacy Windows setup, tray, CUDA runtime and installer instructions do not apply to this app. For complete instructions see the [Chinese Android guide](user-guide.zh-CN.md).
