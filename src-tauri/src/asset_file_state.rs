//! Cheap metadata status. Existing nonempty assets may be user-supplied variants;
//! newly downloaded files are checked against catalog SHA256 before commit.
use std::path::Path;
pub fn installed(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}
pub fn received(path: &Path, size: u64) -> u64 {
    if installed(path) { return size; }
    part_received(path, size)
}

pub fn part_received(path: &Path, size: u64) -> u64 {
    let mut part = path.as_os_str().to_os_string();
    part.push(".part");
    std::fs::metadata(std::path::PathBuf::from(part))
        .ok().filter(|m| m.is_file()).map(|m| m.len().min(size)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_counts_all_files_and_preserves_custom_variants() {
        let root = std::env::temp_dir().join(format!("utai-asset-state-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        let first = root.join("first"); let later = root.join("later");
        std::fs::write(root.join("first.part"), [0; 4]).unwrap();
        std::fs::write(&later, [1; 3]).unwrap();
        assert_eq!(received(&first, 10) + received(&later, 20), 24);
        assert!(!installed(&first)); assert!(installed(&later));
        std::fs::write(&first, []).unwrap();
        assert!(!installed(&first)); assert_eq!(received(&first, 10), 4);
        assert!(!installed(&root));
        std::fs::write(root.join("first.part"), [0; 50]).unwrap();
        assert_eq!(received(&first, 10), 10);
        std::fs::remove_dir_all(root).unwrap();
    }
}
