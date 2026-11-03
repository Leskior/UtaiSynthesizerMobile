//! Diagnostics read kernel counters, not guessed "CPU usage" from elapsed time.
use std::collections::BTreeMap;
use std::time::Instant;

pub fn status_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| line.strip_prefix(name).map(|s| s.trim().to_string()))
}

pub fn memory_kb(text: &str, name: &str) -> u64 {
    status_value(text, name).and_then(|s| s.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

/// stat's comm may contain spaces/parentheses. Fields 14+15 = CPU ticks, 39 = last CPU.
pub fn task_stat(text: &str) -> Option<(u64, usize)> {
    let fields: Vec<_> = text.get(text.rfind(')')? + 1..)?.split_whitespace().collect();
    Some((fields.get(11)?.parse::<u64>().ok()?.saturating_add(fields.get(12)?.parse().ok()?), fields.get(36)?.parse().ok()?))
}

fn tasks() -> BTreeMap<String, (u64, usize)> {
    std::fs::read_dir("/proc/self/task").into_iter().flatten().filter_map(|e| {
        let e = e.ok()?;
        let stat = task_stat(&std::fs::read_to_string(e.path().join("stat")).ok()?)?;
        Some((e.file_name().to_string_lossy().to_string(), stat))
    }).collect()
}

pub struct CpuProbe { started: Instant, ticks: Option<u64>, tasks: BTreeMap<String, (u64, usize)> }
impl CpuProbe {
    pub fn start() -> Self {
        Self { started: Instant::now(), ticks: std::fs::read_to_string("/proc/self/stat").ok().and_then(|s| task_stat(&s).map(|v| v.0)), tasks: tasks() }
    }

    pub fn finish(&self, model: &std::path::Path) {
        let wall = self.started.elapsed().as_secs_f64();
        if wall < 1.0 { return; }
        // Android bionic exposes the actual CLK_TCK; never assume a device's timer rate.
        #[cfg(target_os = "android")]
        let hz = {
            unsafe extern "C" { fn sysconf(name: std::ffi::c_int) -> std::ffi::c_long; }
            // bionic bits/sysconf.h, stable Android NDK constant.
            (unsafe { sysconf(0x0006) }) as f64
        };
        #[cfg(not(target_os = "android"))]
        let hz = 100.0; // Parser tests only; not used for product diagnostics elsewhere.
        let end = std::fs::read_to_string("/proc/self/stat").ok().and_then(|s| task_stat(&s).map(|v| v.0));
        let cpu = self.ticks.zip(end).filter(|_| hz > 0.0).map(|(a, b)| b.saturating_sub(a) as f64 / hz);
        let mut workers: Vec<_> = tasks().into_iter().filter_map(|(tid, (ticks, last_cpu))| {
            let delta = ticks.saturating_sub(self.tasks.get(&tid).map(|v| v.0).unwrap_or(0));
            (delta > 0).then_some((delta, tid, last_cpu))
        }).collect();
        workers.sort_by(|a, b| b.0.cmp(&a.0));
        let top: Vec<_> = workers.iter().take(8).map(|(t, id, core)| format!("{id}:{}ms@lastCPU{core}", (*t as f64 / hz * 1000.0) as u64)).collect();
        let status = std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default();
        let cpuset = std::fs::read_to_string("/proc/thread-self/cpuset").unwrap_or_default();
        tracing::info!("[cpu] model={} wall={wall:.2}s process_cpu_s={cpu:?} avg_busy_cores={:?} allowed={} cpuset={} workers=[{}]; lastCPU is an endpoint sample, not residency", model.file_name().unwrap_or_default().to_string_lossy(), cpu.map(|c| c / wall), status_value(&status, "Cpus_allowed_list:").unwrap_or_else(|| "unavailable".into()), cpuset.trim(), top.join(","));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stat_handles_parentheses_in_thread_names() {
        let mut fields = vec!["0"; 37];
        fields[0] = "R"; fields[11] = "120"; fields[12] = "30"; fields[36] = "7";
        assert_eq!(task_stat(&format!("42 (worker (pool)) {}", fields.join(" "))), Some((150, 7)));
        assert_eq!(task_stat("42 (broken) R 0"), None);
    }
    #[test]
    fn missing_proc_values_are_not_fabricated() {
        assert_eq!(memory_kb("VmRSS:\t3072 kB\n", "VmRSS:"), 3072);
        assert_eq!(memory_kb("", "VmRSS:"), 0);
        assert_eq!(status_value("Cpus_allowed_list:\t0-7", "Cpus_allowed_list:"), Some("0-7".into()));
    }
}
