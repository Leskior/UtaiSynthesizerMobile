//! Android RVC training and compatibility with legacy training data on disk.
//!
//! The native pipeline uses `mobile_preprocess` and `mobile_batch`; the legacy readers
//! and migration chain below preserve existing training projects and their artifacts.

use std::path::{Path, PathBuf};

use crate::{Result, UtaiError};

pub mod dsmanifest;
pub mod mobile_batch;
pub mod mobile_preprocess;
pub mod tpool;
pub mod tproject;
pub mod trun;

/// Migrate all legacy slots at boot and before reclaiming an old data root.
///
/// The order matters: the project migration creates family slots, the pool and run migrations
/// share a layout marker, and the final step re-stamps the migrated pool identities.
pub fn migrate_layouts(root: &Path) {
    // Repair accidental migrations in reserved directories before scanning training projects.
    tproject::unfold_reserved_dirs(root);
    tproject::migrate_legacy_layout(root);
    tpool::migrate_all(root);
    trun::migrate_all(root);
    tpool::migrate_identity_all(root);
}

/// Migrate one existing legacy slot before deleting a run from it.
///
/// Keep the slot-level ordering in sync with [`migrate_layouts`]. Abort on an identity
/// migration refusal: removing the last run can also remove the manifest needed to migrate.
pub fn migrate_one_slot(data_dir: &Path, project_id: &str, family: &str) -> Result<()> {
    let slot = tproject::family_dir(data_dir, project_id, family);
    tpool::migrate_slot(&slot, family)?;
    trun::migrate_slot_runs(data_dir, project_id, family)?;
    match tpool::migrate_slot_identity(&slot, family)? {
        tpool::IdentityOutcome::Refused(why) => {
            Err(UtaiError::Training(format!("SLOT_NOT_MIGRATABLE: {why}")))
        }
        _ => Ok(()),
    }
}

/// Normalize historical backend names to their on-disk family directory.
pub(crate) fn backend_family(backend: &str) -> &str {
    match backend {
        "sovits_diff" => "sovits",
        other => other,
    }
}

/// Detect a pre-project-layout dataset beside its checkpoint files.
pub(crate) fn has_dataset_pool(ws: &Path) -> bool {
    ws.join("dataset.fingerprint").is_file()
        && std::fs::read_dir(ws.join("dataset"))
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
}

/// Detect legacy checkpoints or preprocessing before migration classifies a slot as empty.
pub(crate) fn slot_holds_work(slot: &Path) -> bool {
    // Preserve unreadable slots rather than treating them as empty.
    let runs = match trun::run_dirs(slot) {
        Ok(runs) => runs,
        Err(e) => {
            tracing::error!(
                "cannot enumerate the runs of {} ({e}) — answering 「holds work」 so every guard \
                 in front of a destructive action stays closed",
                slot.display()
            );
            return true;
        }
    };
    runs.iter().any(|run| {
        has_main_progress(run)
            // A complete snapshot can outlive all its run's numbered checkpoints.
            || vocoder_progress_step(run).is_some()
            || diffusion_progress_step(run).unwrap_or(0) > 0
    }) || slot_has_preprocessing(slot)
}

/// Check both pooled and legacy slot-root locations for preprocessing artifacts.
pub(crate) fn slot_has_preprocessing(slot: &Path) -> bool {
    tpool::slot_has_pool(slot)
        || slot.join(tpool::FINGERPRINT).is_file()
        // pre-S76 shape only (dataset/ used to be a sibling of the checkpoints); still true
        // for a directory the migration has not folded yet.
        || has_dataset_pool(slot)
}

/// Read frozen legacy speaker metadata in embedding row order.
///
/// The manifest supplies the order. Older manifests lacked display names, so fall back to
/// `run.json` names matched by slug. Missing carriers are allowed; unreadable or invalid
/// carriers must not be mistaken for an unfrozen run.
pub fn frozen_speakers_of_run(ws: &trun::RunDir) -> Result<Vec<dsmanifest::DsSpeaker>> {
    let read_json = |p: PathBuf| -> Result<Option<serde_json::Value>> {
        let raw = match std::fs::read_to_string(&p) {
            Ok(s) => s,
            // 真的没有:单歌手 run 不写 `speakers`,`sovits_diff` 的 run.json 也可能没有这一段。
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(UtaiError::Training(format!(
                    "FROZEN_SPEAKERS_UNREADABLE: {}: {e}",
                    p.display()
                )))
            }
        };
        // 半写/损坏的 JSON 同样不是「没冻歌手」—— 它是「我读不懂这个载体」。
        serde_json::from_str(&raw).map(Some).map_err(|e| {
            UtaiError::Training(format!("FROZEN_SPEAKERS_UNREADABLE: {}: {e}", p.display()))
        })
    };
    // `run.json` pairs, whether or not the manifest needs them.
    let run_pairs: Vec<(String, String)> = read_json(ws.join("run.json"))?
        .and_then(|v| {
            v.get("speakers").and_then(|s| s.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        Some((
                            e.get("slug")?.as_str()?.to_string(),
                            e.get("name")?.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
        })
        .unwrap_or_default();
    let Some(manifest) = read_json(ws.join("run_manifest.json"))? else {
        return Ok(run_pairs
            .into_iter()
            .map(|(slug, name)| dsmanifest::DsSpeaker { slug, name })
            .collect());
    };
    let str_array = |k: &str| -> Vec<String> {
        manifest[k]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let slugs = str_array("speakers");
    if slugs.is_empty() {
        // single-speaker (no key) — or a manifest that lost it; `run.json` only ever carries
        // the array for a genuine co-training, so this stays empty for single-speaker runs.
        return Ok(run_pairs
            .into_iter()
            .map(|(slug, name)| dsmanifest::DsSpeaker { slug, name })
            .collect());
    }
    let names = str_array("speaker_names");
    Ok(slugs
        .into_iter()
        .enumerate()
        .map(|(i, slug)| {
            let name = names
                .get(i)
                .filter(|n| !n.is_empty())
                .cloned()
                .or_else(|| {
                    run_pairs
                        .iter()
                        .find(|(s, _)| *s == slug)
                        .map(|(_, n)| n.clone())
                })
                .unwrap_or_default();
            dsmanifest::DsSpeaker { slug, name }
        })
        .collect())
}

/// Read the first frozen speaker set in a slot, propagating unreadable run metadata.
pub fn frozen_speakers(
    data_dir: &Path,
    project_id: &str,
    family: &str,
) -> Result<Vec<dsmanifest::DsSpeaker>> {
    let slot = tproject::family_dir(data_dir, project_id, backend_family(family));
    for run in trun::run_dirs(&slot)? {
        let v = frozen_speakers_of_run(&run)?;
        if !v.is_empty() {
            return Ok(v);
        }
    }
    Ok(Vec::new())
}

/// Read a legacy snapshot step only when its marker and all payload files are present.
/// `fallback` handles older markers without a file list.
fn snapshot_step(dir: &Path, sub: &str, fallback: &[&str]) -> Option<u64> {
    let d = dir.join(sub);
    let raw = std::fs::read_to_string(d.join("state.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let listed: Vec<String> = v["files"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let files: Vec<String> = if listed.is_empty() {
        fallback.iter().map(|s| (*s).to_string()).collect()
    } else {
        listed
    };
    if files.is_empty() || !files.iter().all(|f| d.join(f).is_file()) {
        return None;
    }
    v["global_step"].as_u64()
}

/// The shallow-diffusion snapshots, which live one level down in `<slot>/diffusion/` and hold ONE
/// payload file each (that trainer's checkpoint is one file, not a G+D pair).
fn diff_snapshot_step(run: &trun::RunDir, sub: &str) -> Option<u64> {
    snapshot_step(&run.join("diffusion"), sub, &["model.pt"])
}

/// Read a legacy vocoder snapshot using the Lightning payload name as a fallback.
fn voc_snapshot_step(run: &trun::RunDir, sub: &str) -> Option<u64> {
    snapshot_step(run, sub, &["model.ckpt"])
}

/// Read the newest surviving legacy vocoder checkpoint or complete snapshot.
fn vocoder_progress_step(run: &trun::RunDir) -> Option<u64> {
    [
        max_vocoder_ckpt_step(run),
        voc_snapshot_step(run, "resume_best"),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// Read the newest surviving legacy diffusion checkpoint or complete snapshot.
fn diffusion_progress_step(run: &trun::RunDir) -> Option<u64> {
    [
        max_diffusion_step(run),
        diff_snapshot_step(run, "resume_latest"),
        diff_snapshot_step(run, "resume_best"),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// Detect a legacy main-model generator checkpoint, not a similarly named directory.
fn has_main_progress(run: &trun::RunDir) -> bool {
    std::fs::read_dir(run)
        .map(|rd| {
            rd.filter_map(|e| e.ok()).any(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("G_") && n.ends_with(".pth") && e.path().is_file()
            })
        })
        .unwrap_or(false)
}

/// Read the newest numbered legacy vocoder checkpoint step (in Lightning units).
fn max_vocoder_ckpt_step(run: &trun::RunDir) -> Option<u64> {
    let rd = std::fs::read_dir(run).ok()?;
    let mut max: Option<u64> = None;
    for e in rd.filter_map(|e| e.ok()) {
        let n = e.file_name().to_string_lossy().into_owned();
        if let Some(num) = n
            .strip_prefix("model_ckpt_steps_")
            .and_then(|s| s.strip_suffix(".ckpt"))
        {
            if let Ok(v) = num.parse::<u64>() {
                if e.path().is_file() {
                    max = Some(max.map_or(v, |m| m.max(v)));
                }
            }
        }
    }
    max
}

/// Read the newest numbered legacy diffusion checkpoint step; step zero is the base model.
fn max_diffusion_step(run: &trun::RunDir) -> Option<u64> {
    let rd = std::fs::read_dir(run.join("diffusion")).ok()?;
    let mut max: Option<u64> = None;
    for e in rd.filter_map(|e| e.ok()) {
        let n = e.file_name().to_string_lossy().into_owned();
        if let Some(num) = n.strip_prefix("model_").and_then(|s| s.strip_suffix(".pt")) {
            if let Ok(v) = num.parse::<u64>() {
                // `resume_best/` and `resume_latest/` are directories here, and the diffusion
                // snapshot payload inside them is `model.pt` — a directory that happened to be
                // named `model_<digits>.pt` would be reported as the newest checkpoint and then
                // handed to the resume path as one.
                if e.path().is_file() {
                    max = Some(max.map_or(v, |m| m.max(v)));
                }
            }
        }
    }
    max
}

/// Reconstruct an existing project's pre-migration workspace slug.
pub(crate) fn slugify(name: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut base: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    if base.is_empty() {
        base = "model".to_string();
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    format!("{}_{:08x}", base, h.finish() as u32)
}

/// Reproduce the legacy dataset's positional filenames for manifest operations.
pub(crate) fn dataset_rel(slug: Option<&str>, i: usize, src: &str) -> String {
    let ext = Path::new(src)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("wav")
        .to_ascii_lowercase();
    match slug {
        Some(s) => format!("{}/{:03}.{}", s, i, ext),
        None => format!("{:03}.{}", i, ext),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_ws(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("utai_ws_test_{}_{}", tag, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_on_demand_fold_takes_one_slot_all_the_way_to_the_current_layout() {
        let data = tmp_ws("s132_on_demand");
        let id = "proj_ondemand";
        // ⚠ sovits 而不是 rvc:rvc 的池身份要从 `0_gt_wavs` 的 **RIFF 头**读采样率,那要一份
        //    真 wav。这条判据测的是**折叠链**,不是 wav 解析,所以用不需要它的那一家。
        let slot = tproject::family_dir(&data, id, "sovits");
        std::fs::create_dir_all(&slot).unwrap();
        // 一个练过的老形状:预处理产物 + 权重都还在**槽根**上
        std::fs::create_dir_all(slot.join("dataset_44k").join("someslug")).unwrap();
        std::fs::write(
            slot.join("dataset_44k").join("someslug").join("0.wav"),
            b"x",
        )
        .unwrap();
        std::fs::write(slot.join(tpool::FINGERPRINT), b"abc123").unwrap();
        std::fs::write(slot.join("G_2333333.pth"), b"x").unwrap();
        std::fs::write(
            slot.join("run_manifest.json"),
            br#"{"backend":"sovits","aug_copies":0,"n_speakers":1}"#,
        )
        .unwrap();
        assert_eq!(
            tpool::read_slot_meta(&slot).map(|m| m.layout).unwrap_or(0),
            0,
            "夹具前提:这就是一个会话中途新建的槽的形状"
        );

        migrate_one_slot(&data, id, "sovits").expect("这个槽是可判定的,必须折得动");

        assert_eq!(
            tpool::read_slot_meta(&slot).map(|m| m.layout).unwrap_or(0),
            tpool::SLOT_LAYOUT_POOL_ID,
            "按需折叠必须把槽送到**当前** layout —— 停在 3 的槽正是 `slot_facts` 那两扇\
             永久死胡同的入口,而 ④e 接下来就要在这个槽里铸第二个 run"
        );
        // …而且是真的折了,不是把 marker 一盖了事
        assert!(
            !slot.join("G_2333333.pth").is_file(),
            "权重应该已经进 runs/<id>/"
        );
        assert!(
            !slot.join(tpool::FINGERPRINT).is_file(),
            "池产物应该已经进 pools/<id>/"
        );
        assert_eq!(
            trun::list_runs(&slot).unwrap().len(),
            1,
            "折出来恰好一个 run"
        );

        // 幂等:再跑一次什么都不该变(准入会在每一次「再训一个」之前调它)
        migrate_one_slot(&data, id, "sovits").expect("幂等");
        assert_eq!(trun::list_runs(&slot).unwrap().len(), 1);

        // ⛔ 不可判定 ⇒ **Err**,不是「Refused 但返回 Ok」。开机链把 Refused 当成一个真实的
        // 答案(下次开机再看),而这里下一步就是铸第二个 run —— 那之后「下次开机」永远等不到。
        // 摆成 layout 3 的形状,而池的指纹**读不动**(目录冒充文件)⇒ 3→4 只能 Refused
        let slot2 = tproject::family_dir(&data, "proj_bad", "sovits");
        let r2 = trun::runs_root(&slot2).join("r000000000000");
        std::fs::create_dir_all(&r2).unwrap();
        std::fs::write(
            r2.join("run_manifest.json"),
            br#"{"backend":"sovits","aug_copies":0,"n_speakers":1}"#,
        )
        .unwrap();
        std::fs::create_dir_all(
            tpool::pools_root(&slot2)
                .join("p_x")
                .join(tpool::FINGERPRINT),
        )
        .unwrap();
        tpool::write_slot_meta(
            &slot2,
            &tpool::SlotMeta {
                layout: trun::SLOT_LAYOUT_RUNS,
                ..Default::default()
            },
        )
        .unwrap();
        let e = migrate_one_slot(&data, "proj_bad", "sovits")
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("SLOT_NOT_MIGRATABLE") || e.contains("POOL_"),
            "一个判不了的槽必须响亮拒绝这次操作: {e}"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn slot_readers_refuse_rather_than_answer_permissively_when_the_runs_cannot_be_listed() {
        let data = tmp_ws("s132_unlistable");
        let id = "proj_unlistable";
        let slot = tproject::family_dir(&data, id, "rvc");
        std::fs::create_dir_all(trun::runs_root(&slot).join(trun::legacy_run_id("rvc"))).unwrap();
        std::fs::write(
            trun::runs_root(&slot)
                .join(trun::legacy_run_id("rvc"))
                .join("G_1.pth"),
            b"x",
        )
        .unwrap();
        // pre: with a readable container this slot holds work and freezes nothing
        assert!(
            slot_holds_work(&slot),
            "fixture pre-condition: this slot DOES hold work"
        );
        assert!(frozen_speakers(&data, id, "rvc").unwrap().is_empty());

        // now the container cannot be enumerated (a FILE where the directory should be — the
        // portable stand-in for an ACL / open handle / 网盘 placeholder)
        std::fs::remove_dir_all(trun::runs_root(&slot)).unwrap();
        std::fs::write(trun::runs_root(&slot), b"not a directory").unwrap();

        assert!(
            slot_holds_work(&slot),
            "an unreadable `runs/` must still answer 「holds work」 — `false` here is what removes \
             TRAINING_WIPE_NOT_CONFIRMED and makes the sibling-slot PROJECT_DATASET_IN_USE \
             pre-check fail open, both without changing anything on screen"
        );
        let e = frozen_speakers(&data, id, "rvc").unwrap_err().to_string();
        assert!(
            e.contains("RUNS_DIR_UNREADABLE"),
            "EMPTY is the permissive answer for every consumer of this (it is what lets \
             DATASET_SPEAKERS_FROZEN through), so it must not double as「我没看成」: {e}"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn frozen_speakers_reads_both_carriers_and_keeps_order_without_names() {
        let data = tmp_ws("frozen");
        let id = "proj_1";
        let ws = tproject::family_dir(&data, id, "rvc");
        std::fs::create_dir_all(&ws).unwrap();
        let write = |name: &str, v: serde_json::Value| {
            std::fs::write(ws.join(name), serde_json::to_string(&v).unwrap()).unwrap()
        };

        // 1. the durable pair
        write(
            "run_manifest.json",
            serde_json::json!({
                "backend": "rvc",
                "n_speakers": 2,
                "speakers": ["sayo_a", "teto_b"],
                "speaker_names": ["sayo", "teto"],
            }),
        );
        let f = frozen_speakers(&data, id, "rvc").unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].slug.as_str(), f[0].name.as_str()), ("sayo_a", "sayo"));
        assert_eq!((f[1].slug.as_str(), f[1].name.as_str()), ("teto_b", "teto"));

        // 2. pre-`speaker_names` workspace: names live only in run.json, matched BY SLUG —
        //    and note run.json lists them in the OTHER order, which must not reorder anything
        write(
            "run_manifest.json",
            serde_json::json!({
                "backend": "rvc",
                "n_speakers": 2,
                "speakers": ["sayo_a", "teto_b"],
            }),
        );
        write(
            "run.json",
            serde_json::json!({
                "speakers": [
                    {"slug": "teto_b", "name": "teto"},
                    {"slug": "sayo_a", "name": "sayo"},
                ]
            }),
        );
        let f = frozen_speakers(&data, id, "rvc").unwrap();
        assert_eq!(
            f.iter().map(|s| s.slug.as_str()).collect::<Vec<_>>(),
            vec!["sayo_a", "teto_b"],
            "the MANIFEST owns the emb_g order; run.json only supplies names"
        );
        assert_eq!(f[0].name, "sayo");
        assert_eq!(f[1].name, "teto");

        // 3. A later diffusion run omitted the speaker names; order is still recoverable.
        write("run.json", serde_json::json!({"backend": "sovits_diff"}));
        let f = frozen_speakers(&data, id, "rvc").unwrap();
        assert_eq!(f.len(), 2, "the order is still recoverable");
        assert!(f.iter().all(|s| s.name.is_empty()));
        // 4. single-speaker: neither carrier has a speakers array
        let ws2 = tproject::family_dir(&data, id, "sovits");
        std::fs::create_dir_all(&ws2).unwrap();
        std::fs::write(
            ws2.join("run_manifest.json"),
            serde_json::to_string(&serde_json::json!({"backend": "sovits", "version": "4.1"}))
                .unwrap(),
        )
        .unwrap();
        assert!(frozen_speakers(&data, id, "sovits").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn invalid_speaker_metadata_is_not_reported_as_missing() {
        let data = tmp_ws("damaged_speakers");
        let slot = tproject::family_dir(&data, "legacy", "rvc");
        std::fs::create_dir_all(&slot).unwrap();
        assert!(frozen_speakers(&data, "legacy", "rvc").unwrap().is_empty());
        std::fs::write(slot.join("run_manifest.json"), b"{").unwrap();
        assert!(frozen_speakers(&data, "legacy", "rvc")
            .unwrap_err()
            .to_string()
            .contains("FROZEN_SPEAKERS_UNREADABLE"));
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn complete_legacy_snapshots_keep_the_slot_from_appearing_empty() {
        for (dir, payload) in [
            ("resume_best", "model.ckpt"),
            ("diffusion/resume_latest", "model.pt"),
        ] {
            let slot = tmp_ws("snapshot_only");
            let snapshot = slot.join(dir);
            std::fs::create_dir_all(&snapshot).unwrap();
            std::fs::write(snapshot.join("state.json"), br#"{"global_step":42}"#).unwrap();
            assert!(!slot_holds_work(&slot), "marker alone: {dir}");
            std::fs::write(snapshot.join(payload), b"checkpoint").unwrap();
            assert!(slot_holds_work(&slot), "complete snapshot: {dir}");
            std::fs::remove_dir_all(&slot).unwrap();
        }
    }

    #[test]
    fn slot_holds_work_covers_every_artifact_class() {
        let empty = tmp_ws("empty");
        assert!(!slot_holds_work(&empty), "empty leftover dir holds nothing");

        let main = tmp_ws("main");
        std::fs::write(main.join("G_2333333.pth"), b"x").unwrap();
        assert!(slot_holds_work(&main), "rvc/sovits main checkpoint");

        let voc = tmp_ws("voc");
        std::fs::write(voc.join("model_ckpt_steps_4000.ckpt"), b"x").unwrap();
        assert!(slot_holds_work(&voc), "vocoder lightning checkpoint");

        let diff = tmp_ws("diff");
        std::fs::create_dir_all(diff.join("diffusion")).unwrap();
        std::fs::write(diff.join("diffusion").join("model_5000.pt"), b"x").unwrap();
        assert!(slot_holds_work(&diff), "diffusion progress");

        // model_0.pt = the seeded base only (step 0) — no user progress yet.
        let base_only = tmp_ws("base");
        std::fs::create_dir_all(base_only.join("diffusion")).unwrap();
        std::fs::write(base_only.join("diffusion").join("model_0.pt"), b"x").unwrap();
        assert!(
            !slot_holds_work(&base_only),
            "seeded diffusion base is not progress"
        );

        // preprocessing alone is HOURS of work — a slot with a fingerprint but no checkpoint
        // yet is just「刚开始练」, and it is also what makes a sibling slot count as "using"
        // the shared dataset.
        let pre = tmp_ws("pre");
        std::fs::write(pre.join("dataset.fingerprint"), b"abc").unwrap();
        assert!(slot_holds_work(&pre), "preprocessing counts as work");
        let _ = std::fs::remove_dir_all(pre);

        // an imported dataset pool alone is worth protecting: re-importing costs minutes.
        let pool = tmp_ws("pool");
        std::fs::create_dir_all(pool.join("dataset")).unwrap();
        std::fs::write(pool.join("dataset").join("000.wav"), b"x").unwrap();
        std::fs::write(pool.join("dataset.fingerprint"), b"abc").unwrap();
        assert!(slot_holds_work(&pool), "imported dataset pool");

        for d in [empty, main, voc, diff, base_only, pool] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
