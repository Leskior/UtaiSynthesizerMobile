# Mobile RVC developer tools

These tools run on a development host, never in the Android APK. The production paths are Rust preprocessing and RVCT batch construction, and the Android ORT Java training loop.

- `../build-ort-training-android.sh`: rebuild the Android ORT 1.24.3 training-enabled SDK under WSL/Linux. You need Linux NDK r27c, JDK 17, Android SDK platform 34, Ninja, protoc, Python and the matching populated ORT source and RE2 trees. The APK build consumes the matching `.so` files and the AAR's `classes.jar`, checks their pinned hashes, and must not mix stock inference-only binaries with the training JNI.
- `export_generator.py`, `export_discriminator.py`, `graph_tools.py`: export and assemble training graphs from a local RVC v2 reference fixture and base weights. Put the repository root and `training/` on `PYTHONPATH`; use CPU PyTorch, NumPy, SciPy, librosa, ONNX and a compatible ORT Training host build. Do not replace it with an inference-only ORT wheel. Copy this tool directory to a scratch workspace before regenerating anything. `desktop_fixture.py` expects `../desktop-baseline/config.json` and `../desktop-baseline/slot/runs/baseline/{config.json,filelist.txt}` relative to that copy. WAVs, NPY, weights and run data are local-only. Only the generated G inference branch uses the stock converter's stable NSF oscillator; the training formula is unchanged.
- `test_generator.py`, `test_discriminator.py`, `test_alternation.py`: host comparison and paired G/D optimizer checkpoint replay. The scripts use generated fixture paths and are development checks, not a hermetic test suite.

Version training packs independently of the APK. Before replacing a pack, check the eight file hashes, the crop-audio vs full-inference output names, and that both optimizer states resume together. Keep any private audio or checkpoints outside Git. See [Android support and limitations](../../../docs/ANDROID_PORT_AUDIT.md) for user-facing scope.

For the stable G inference branch, compare the **post-update ORT output** with a stock v2/40 kHz ONNX rebound from the same generator parameters:

```sh
python scripts/android/probe_rvc_training_parity.py \
  inference-after-update.onnx stock-rebound.onnx --require-parity
```

Use `--trained-prefix ''` only for the standalone pre-merge branch. The gate checks 12/40/73/137 frames with both steady and varying F0 and an unvoiced span. It controls graph randomness for comparison and emits metrics only. `common_source_wave` is a diagnosis, not the shipping waveform gate. A passing standalone branch does not certify the ORT merge, checkpoint substitution, or an Android export.
