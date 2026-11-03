/// MyApp's translated NNAPI driver corrupts the heap after otherwise valid
/// inference. XNNPACK and CPU complete the same workload without this failure.
pub fn effective_mode<'a>(requested: &'a str, target_arch: &str, device_abi: &str) -> &'a str {
    let translated = matches!(target_arch, "aarch64" | "arm")
        && matches!(device_abi, "x86_64" | "x86");
    if translated && matches!(requested, "" | "auto") { "xnn" } else { requested }
}

/// XNNPACK 1.24.3 reproduces node_view_8's {1,192}->{N,1,192} error in this
/// dynamic-note graph. CPU passes all seven reference fixtures with zero theta drift.
pub fn requires_cpu_only(path: &std::path::Path) -> bool {
    path.file_name().is_some_and(|name| name == "autotune_a1.onnx")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_phone_keeps_automatic_acceleration() {
        assert_eq!(effective_mode("auto", "aarch64", "arm64-v8a"), "auto");
        assert_eq!(effective_mode("auto", "arm", "armeabi-v7a"), "auto");
        assert_eq!(effective_mode("auto", "x86_64", "x86_64"), "auto");
        assert_eq!(effective_mode("auto", "aarch64", ""), "auto");
    }

    #[test]
    fn translated_arm_uses_xnnpack_without_nnapi() {
        assert_eq!(effective_mode("auto", "aarch64", "x86_64"), "xnn");
        assert_eq!(effective_mode("", "arm", "x86"), "xnn");
    }

    #[test]
    fn explicit_diagnostic_modes_are_preserved() {
        for mode in ["off", "cpu", "xnn", "nnapi"] {
            assert_eq!(effective_mode(mode, "aarch64", "x86_64"), mode);
        }
    }

    #[test]
    fn dynamic_autotune_avoids_xnnpack_without_disabling_voice_acceleration() {
        assert!(requires_cpu_only(std::path::Path::new("models/auxiliary/autotune_a1.onnx")));
        assert!(!requires_cpu_only(std::path::Path::new("models/voices/voice.onnx")));
        assert!(!requires_cpu_only(std::path::Path::new("models/auxiliary/score2cv_768.onnx")));
    }
}
