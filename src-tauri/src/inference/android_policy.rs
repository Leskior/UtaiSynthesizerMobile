/// MyApp's translated NNAPI driver corrupts the heap after otherwise valid
/// inference. XNNPACK and CPU complete the same workload without this failure.
pub fn effective_mode<'a>(requested: &'a str, target_arch: &str, device_abi: &str) -> &'a str {
    let translated = matches!(target_arch, "aarch64" | "arm")
        && matches!(device_abi, "x86_64" | "x86");
    if translated && matches!(requested, "" | "auto") { "xnn" } else { requested }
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
}
