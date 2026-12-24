//! Compatibility entry points for legacy Python model conversion.
//!
//! Android has native RVC import and FAISS decoding; it does not run Python converters.

use std::path::Path;

use super::ModelType;
use crate::{Result, UtaiError};

fn python_conversion_unsupported() -> Result<()> {
    // Preserve the error variant and message previously returned by the resolver.
    Err(UtaiError::Pyenv("ANDROID_PYTHON_UNSUPPORTED".into()))
}

/// Legacy `.pth` checkpoint to ONNX conversion (including the JSON sidecar).
pub fn convert_pth_to_onnx(
    _pth_path: &Path,
    _onnx_path: &Path,
    _model_type: &ModelType,
    _app_dir: &Path,
) -> Result<()> {
    python_conversion_unsupported()
}

#[cfg(target_os = "android")]
pub fn convert_index_to_npy(
    index_path: &Path,
    output_path: &Path,
    _app_dir: &Path,
    expected_dim: u32,
) -> Result<()> {
    use std::{fs, io::{BufReader, BufWriter, Write}};
    let mut source = BufReader::with_capacity(64 * 1024, fs::File::open(index_path)?);
    // Do not publish a partial or wrong-width NPY. Never overwrite a staging file.
    let staging = output_path.with_extension(format!("npy.tmp-{:016x}", rand::random::<u64>()));
    let file = fs::OpenOptions::new().write(true).create_new(true).open(&staging)?;
    let result = (|| -> Result<()> {
        let mut out = BufWriter::with_capacity(128 * 1024, file);
        let (rows, dim) = super::faiss_flat::convert(&mut source, &mut out)
            .map_err(|e| UtaiError::Model(format!("RVC index: {e}")))?;
        if expected_dim != 0 && dim != u64::from(expected_dim) {
            return Err(UtaiError::Model(format!(
                "RVC index has {dim} features per row; this voice requires {expected_dim}"
            )));
        }
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        fs::rename(&staging, output_path)?;
        tracing::info!("Android FAISS import: {rows} rows, {dim} features; no Python runtime");
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(staging); }
    result
}

#[cfg(not(target_os = "android"))]
pub fn convert_index_to_npy(
    _index_path: &Path,
    _output_path: &Path,
    _app_dir: &Path,
    _expected_dim: u32,
) -> Result<()> {
    python_conversion_unsupported()
}

/// Legacy SoVITS cluster/retrieval conversion to per-speaker `.npy` files.
pub fn convert_cluster_assets(_input: &Path, _outdir: &Path, _app_dir: &Path) -> Result<()> {
    python_conversion_unsupported()
}

/// Legacy SoVITS shallow-diffusion checkpoint conversion (`encoder.onnx`,
/// `denoiser.onnx`, and `diffusion.json`).
pub fn convert_diffusion_assets(
    _input: &Path,
    _config: Option<&Path>,
    _outdir: &Path,
    _app_dir: &Path,
) -> Result<()> {
    python_conversion_unsupported()
}

/// Legacy NSF-HiFiGAN checkpoint conversion (`<stem>.onnx`, `<stem>.json`,
/// and `<stem>_mel.npy`).
pub fn convert_vocoder_to_onnx(
    _input: &Path,
    _config: Option<&Path>,
    _outdir: &Path,
    _stem: &str,
    _app_dir: &Path,
) -> Result<()> {
    python_conversion_unsupported()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_python_converters_report_unsupported() {
        let input = Path::new("checkpoint");
        let out = Path::new("output");
        let app_dir = Path::new("app");
        for result in [
            convert_pth_to_onnx(input, out, &ModelType::Rvc, app_dir),
            #[cfg(not(target_os = "android"))]
            convert_index_to_npy(input, out, app_dir, 0),
            convert_cluster_assets(input, out, app_dir),
            convert_diffusion_assets(input, None, out, app_dir),
            convert_vocoder_to_onnx(input, None, out, "vocoder", app_dir),
        ] {
            let err = result.unwrap_err();
            assert!(matches!(&err, UtaiError::Pyenv(code) if code == "ANDROID_PYTHON_UNSUPPORTED"));
            assert_eq!(
                err.to_string(),
                "Runtime pack error: ANDROID_PYTHON_UNSUPPORTED"
            );
        }
    }
}
