//! Metadata preparation for known, already-ONNX UVR MDX-Net models.
//! Registry and tail fingerprint contract: converter/architectures/mdx_net.py.
//! This does not convert PyTorch weights or replace ORT graph validation at load time.
use std::{io::{Read, Seek, SeekFrom, Write}, path::Path};

fn configuration(hash: &str) -> Option<serde_json::Value> {
    const HOP: usize = 1024;
    let (fft, dim_f, dim_t, gain, primary, residual) = match hash {
        "2f5501189a2f6db6349916fabe8c90de" => (6144, 2048, 256, 1.035, "vocals", "instrumental"),
        "1d64a6d2c30f709b8c9b4ce1366d96ee" => (5120, 2048, 256, 1.065, "instrumental", "vocals"),
        "0f2a6bc5b49d87d64728ee40e23bceb1" => (5120, 2560, 256, 1.019, "instrumental", "vocals"),
        "cd5b2989ad863f116c855db1dfe24e39" => (6144, 3072, 512, 1.035, "reverb", "no reverb"),
        "b02be2d198d4968a121030cf8950b492" => (5120, 2560, 256, 1.02, "no crowd", "crowd"),
        _ => return None,
    };
    Some(serde_json::json!({
        "type": "mdx_net", "sample_rate": 44100, "stereo": true, "num_stems": 1,
        "n_fft": fft, "hop_length": HOP, "win_length": fft, "dim_f": dim_f,
        "dim_t": dim_t, "chunk_size": HOP * (dim_t - 1), "num_overlap": 2, "batch_size": 1,
        "compensate": gain, "stem_names": [primary], "residual_name": residual,
    }))
}

fn tail_hash(path: &Path) -> std::io::Result<String> {
    const TAIL: u64 = 10_000 * 1024;
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
    let mut bytes = Vec::with_capacity(size.min(TAIL) as usize);
    file.read_to_end(&mut bytes)?;
    Ok(format!("{:x}", md5::compute(bytes)))
}

/// Generate only missing metadata for a fingerprinted, known model. Never guess by filename.
pub fn ensure_config(model: &Path) -> Result<(), String> {
    let config = model.with_extension("json");
    if config.exists() { return Ok(()); }
    let hash = tail_hash(model).map_err(|e| format!("MODEL_CONFIG_INVALID: {e}"))?;
    let data = configuration(&hash).ok_or_else(|| format!("MODEL_CONFIG_INVALID: unknown MDX fingerprint {hash}"))?;
    let bytes = serde_json::to_vec_pretty(&data).map_err(|e| format!("MODEL_CONFIG_INVALID: {e}"))?;
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&config)
        .map_err(|e| format!("MODEL_CONFIG_INVALID: {e}"))?;
    let written = out.write_all(&bytes).and_then(|_| out.sync_all());
    drop(out);
    if let Err(e) = written {
        let _ = std::fs::remove_file(config);
        return Err(format!("MODEL_CONFIG_INVALID: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_matches_upstream_including_opposite_primary_stems() {
        // Parse the reference as data, without importing Python or its ML dependencies.
        let reference = include_str!("../../../converter/architectures/mdx_net.py");
        for hash in [
            "2f5501189a2f6db6349916fabe8c90de",
            "1d64a6d2c30f709b8c9b4ce1366d96ee",
            "0f2a6bc5b49d87d64728ee40e23bceb1",
            "cd5b2989ad863f116c855db1dfe24e39",
            "b02be2d198d4968a121030cf8950b492",
        ] {
            let config = configuration(hash).unwrap();
            let block = reference.split(hash).nth(1).unwrap().split('}').next().unwrap();
            for key in ["n_fft", "dim_f", "dim_t", "compensate"] {
                assert!(block.contains(&format!("\"{key}\": {}", config[key])));
            }
            assert_eq!(config["chunk_size"], 1024 * (config["dim_t"].as_u64().unwrap() - 1));
            for key in ["stem_names", "residual_name"] {
                let value = if key == "stem_names" { &config[key][0] } else { &config[key] };
                assert!(block.contains(&format!("\"{key}\": {}{}", if key == "stem_names" { "[" } else { "" }, value)));
            }
        }
        assert!(configuration("unknown").is_none());
    }

    #[test]
    fn unknown_models_never_receive_guessed_metadata() {
        let dir = std::env::temp_dir().join(format!("utai-mdx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("UVR_MDXNET_KARA.onnx");
        std::fs::write(&model, b"not the known graph").unwrap();
        assert!(ensure_config(&model).unwrap_err().starts_with("MODEL_CONFIG_INVALID"));
        assert!(!model.with_extension("json").exists());
        // Explicit user metadata is retained, including for an unregistered model.
        std::fs::write(model.with_extension("json"), b"explicit config").unwrap();
        ensure_config(&model).unwrap();
        assert_eq!(std::fs::read(model.with_extension("json")).unwrap(), b"explicit config");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fingerprint_uses_the_uvr_tail_window() {
        let file = std::env::temp_dir().join(format!("utai-mdx-tail-{}", std::process::id()));
        let tail = vec![7u8; 10_000 * 1024];
        let mut bytes = vec![1, 2, 3];
        bytes.extend_from_slice(&tail);
        std::fs::write(&file, bytes).unwrap();
        assert_eq!(tail_hash(&file).unwrap(), format!("{:x}", md5::compute(tail)));
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(tail_hash(&file).unwrap(), "900150983cd24fb0d6963f7d28e17f72");
        std::fs::remove_file(file).unwrap();
    }
}
