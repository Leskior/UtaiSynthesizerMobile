"""Create a WSL-path view of the immutable Windows desktop RVC fixture."""
import json
import os
from pathlib import Path


def _wsl_path(value):
    if os.name == "nt":
        return value
    if not isinstance(value, str) or len(value) < 3 or value[1:3] not in (":\\", ":/"):
        return value
    drive = value[0].lower()
    tail = value[3:].replace("\\", "/")
    return f"/mnt/{drive}/{tail}"


def _map_paths(value):
    if isinstance(value, dict):
        return {key: _map_paths(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_map_paths(item) for item in value]
    return _wsl_path(value)


def prepare_desktop_fixture(work, config):
    r"""Clone run metadata/filelist and map Windows D: paths into /mnt/d."""
    source_root = Path(work).parent / "desktop-baseline"
    source_run = source_root / "slot" / "runs" / "baseline"
    target_run = Path(work) / "wsl-desktop-baseline" / "slot" / "runs" / "baseline"
    target_run.mkdir(parents=True, exist_ok=True)

    run_config = json.loads((source_run / "config.json").read_text(encoding="utf-8"))
    (target_run / "config.json").write_text(
        json.dumps(run_config, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    lines = (source_run / "filelist.txt").read_text(encoding="utf-8").splitlines()
    mapped = ["|".join(_wsl_path(part) for part in line.split("|")) for line in lines]
    (target_run / "filelist.txt").write_text("\n".join(mapped) + "\n", encoding="utf-8")

    mapped_config = _map_paths(config)
    mapped_config["run_dir"] = str(target_run)
    mapped_config["workspace"] = str(target_run.parents[2])
    return mapped_config


def load_export_hparams(config):
    """Use the baseline model/data settings, without loading the desktop trainer."""
    from utai_train.rvc.train_utils import get_hparams_from_file

    run = Path(config["run_dir"])
    hparams = get_hparams_from_file(run / "config.json")
    hparams.data.training_files = str(run / "filelist.txt")
    hparams.sample_rate = config["sample_rate"]
    return hparams
