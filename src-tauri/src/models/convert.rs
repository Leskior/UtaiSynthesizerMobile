//! Compatibility entry points for legacy Python model conversion.
//!
//! The Android app imports preconverted assets; it does not run Python converters.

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

/// Legacy FAISS `.index` to `.npy` conversion.
pub fn convert_index_to_npy(
    _index_path: &Path,
    _output_path: &Path,
    _app_dir: &Path,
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
            convert_index_to_npy(input, out, app_dir),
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
