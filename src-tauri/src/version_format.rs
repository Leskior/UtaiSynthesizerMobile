//! Public Android versions have a fourth component; the first three track upstream.
pub fn version_number(value: &str) -> Option<[u64; 4]> {
    let parts: Vec<_> = value.split('.').collect();
    if !matches!(parts.len(), 3 | 4) || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    Some([parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].parse().ok()?,
        if parts.len() == 4 { parts[3].parse().ok()? } else { 0 }])
}

/// Cargo/Tauri require SemVer, so 0.12.4+android.1 is displayed as 0.12.4.1.
pub fn display_version(package: &str) -> Option<String> {
    let (base, revision) = package.split_once("+android.")?;
    if base.split('.').count() != 3 { return None; }
    let display = format!("{base}.{revision}");
    version_number(&display)?;
    Some(display)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_revisions_preserve_upstream_order_and_legacy_releases() {
        assert!(version_number("0.12.4.10") > version_number("0.12.4.9"));
        assert!(version_number("0.12.5.0") > version_number("0.12.4.999"));
        assert!(version_number("0.12.4.1") > version_number("0.12.4"));
        assert_eq!(version_number("0.12.4"), version_number("0.12.4.0"));
        for bad in ["0.12", "0.12.4.1.2", "0.12.4.-1", "0.12.4.1/../apk", "0.12.4.18446744073709551616"] {
            assert!(version_number(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn internal_semver_converts_to_public_android_name() {
        assert_eq!(display_version("0.12.4+android.1").as_deref(), Some("0.12.4.1"));
        assert!(display_version("0.12.4-beta.1+android.1").is_none());
        assert!(display_version("0.12.4+android.1.2").is_none());
    }
}
