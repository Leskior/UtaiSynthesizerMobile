use crate::separation::SeparationState;
use crate::AppState;

/// Rust-visible long tasks, used by the shared pre-flight guards below.
pub fn running_tasks_of(state: &AppState) -> Vec<String> {
    let mut tasks: Vec<String> = state.active_tasks.lock().keys().cloned().collect();
    if matches!(
        state.separation.status().state,
        SeparationState::LoadingModel | SeparationState::Separating
    ) {
        tasks.push("separation".to_string());
    }
    // S74b: voice conversion / vocal rendering and the audition family register NO entry in
    // active_tasks (run_rvc, run_sovits, render_vocal_segment, run_autotune have no begin_task), so
    // a list built only from active_tasks silently omitted the very jobs that hold the inference
    // model files open — the delete pre-flight below would have called a machine "idle" mid-render.
    // These two flags are also checked by acquire_convert_slot (lib.rs); keep the checks in step.
    if crate::commands::inference::voice_render_active() {
        tasks.push("render".to_string());
    }
    if crate::commands::audition::AUDITION_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) {
        tasks.push("audition".to_string());
    }
    tasks
}

/// Preflight for package removal or changes to inference settings. A live job may still
/// need its on-disk graphs, runtime state or cached sessions.
///
/// Deliberately FAIL-CLOSED and coarse: ANY running task blocks ANY package delete. A per-package
/// "which family could be using this" matrix would be an enumeration, and an enumeration that
/// misses a newly added task id fails OPEN — silently allowing exactly the delete that corrupts a
/// run (the S61 cleanup-protection-set lesson: enumerate every holder, or don't enumerate).
/// The cost of being coarse is only that the user waits for a job to finish.
///
/// Returns the running task ids so the caller can name them.
pub fn ensure_idle_for_package_delete(state: &AppState) -> Result<(), String> {
    let tasks = running_tasks_of(state);
    if tasks.is_empty() {
        Ok(())
    } else {
        Err(format!("DELETE_WHILE_BUSY: {}", tasks.join(",")))
    }
}
