//! Estimación por reparto de la descarga según la fracción de tiempo de CPU
//! de cada app. Incluye los procesos auxiliares y deja el reposo sin atribuir.
use malus_de_common::battery::{impact::{self, Energy, Log, SYSTEM}, Battery};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::time::Instant;

#[derive(Default)]
pub(super) struct Meter {
    previous: Option<Snapshot>,
    launchers: HashMap<String, String>,
}

struct Snapshot {
    ts: i64,
    clock: Instant,
    watts: Option<f64>,
    energy: Option<u64>,
    total: u64,
    processes: HashMap<u32, Process>,
}

#[derive(Debug, PartialEq)]
struct Process {
    parent: u32,
    started: u64,
    ticks: u64,
    app: Option<String>,
}

fn process_stat(raw: &str) -> Option<Process> {
    // El nombre entre paréntesis puede contener espacios y paréntesis.
    let mut fields = raw.rsplit_once(')')?.1.split_ascii_whitespace();
    let parent = fields.nth(1)?.parse().ok()?; // ppid, campo 4
    let user: u64 = fields.nth(9)?.parse().ok()?; // utime, campo 14
    let system = fields.next()?.parse::<u64>().ok()?;
    let started = fields.nth(6)?.parse().ok()?; // starttime, campo 22
    Some(Process { parent, started, ticks: user.saturating_add(system), app: None })
}

fn collect(ts: i64, pack: &Battery, launchers: &HashMap<String, String>) -> Option<Snapshot> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    // Los primeros ocho contadores ya incluyen los ticks de máquinas virtuales.
    let total = stat.lines().next()?.split_ascii_whitespace().skip(1).take(8)
        .filter_map(|s| s.parse::<u64>().ok()).sum();
    let energy = pack.path.as_ref().and_then(|dir| {
        fs::read_to_string(dir.join("energy_now")).ok()?.trim().parse().ok()
    });
    let mut processes = HashMap::new();
    let uid = unsafe { libc::getuid() };
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else { continue };
        if !entry.metadata().is_ok_and(|m| m.uid() == uid) { continue }
        let Ok(raw) = fs::read_to_string(entry.path().join("stat")) else { continue };
        let Some(mut p) = process_stat(&raw) else { continue };
        p.app = malus_de_common::menubar_apps::app_id_of_process(pid)
            .and_then(|id| launchers.get(&id.to_lowercase()).cloned());
        processes.insert(pid, p);
    }
    Some(Snapshot { ts, clock: Instant::now(), watts: pack.watts, energy, total, processes })
}

impl Snapshot {
    fn owner<'a>(&'a self, p: &'a Process) -> Option<&'a str> {
        if let Some(name) = &p.app { return Some(name) }
        let mut parent = p.parent;
        for _ in 0..16 {
            let ancestor = self.processes.get(&parent)?;
            if let Some(name) = &ancestor.app { return Some(name) }
            parent = ancestor.parent;
        }
        None
    }

    fn estimate(&self, old: &Snapshot) -> Option<Energy> {
        let elapsed = self.ts - old.ts;
        let awake = self.clock.duration_since(old.clock).as_secs_f64();
        let total = self.total.checked_sub(old.total)?;
        if total == 0 || !(1..=120).contains(&elapsed) || (awake - elapsed as f64).abs() > 3.0 {
            return None;
        }
        let spent = match (old.energy, self.energy) {
            // Si el contador se actualiza a saltos, integrar también la potencia
            // en los intervalos planos contaría la misma descarga dos veces.
            (Some(start), Some(end)) => start.checked_sub(end)?,
            _ => ((self.watts? + old.watts?) * 0.5 * awake * 1e6 / 3600.0).round() as u64,
        };
        if spent == 0 { return None }
        let mut result = Energy::new();
        let mut rest = spent;
        for (pid, process) in &self.processes {
            let Some(before) = old.processes.get(pid) else { continue };
            if before.started != process.started || process.ticks <= before.ticks { continue }
            let Some(name) = self.owner(process) else { continue };
            let ticks = process.ticks - before.ticks;
            let amount = (spent.saturating_mul(ticks) / total).min(rest);
            *result.entry(name.to_string()).or_default() += amount;
            rest -= amount;
        }
        result.insert(SYSTEM.into(), rest);
        Some(result)
    }
}

impl Meter {
    pub(super) fn tick(&mut self, pack: Option<&Battery>, now: i64) -> Vec<(String, u64)> {
        if !impact::enabled() {
            self.launchers.clear();
            Log::clear();
            self.previous = None;
            return Vec::new();
        }
        // Ajustes puede borrar el registro de actividad entre dos muestras.
        let mut log = Log::load();
        let mut changed = log.prune(now);
        let next = pack.filter(|p| !p.plugged && p.status == "Discharging").and_then(|p| {
            if self.launchers.is_empty() {
                for entry in malus_de_common::apps::index_applications() {
                    for id in entry.matchers {
                        if !matches!(id.as_str(), "env" | "flatpak" | "snap" | "sh") {
                            self.launchers.insert(id, entry.name.clone());
                        }
                    }
                }
            }
            collect(now, p, &self.launchers)
        });
        if let (Some(a), Some(b)) = (&self.previous, &next) {
            if let Some(amounts) = b.estimate(a) {
                log.add(now, amounts);
                changed = true;
            }
        }
        self.previous = next;
        if changed {
            if let Err(err) = log.save() { tracing::warn!("Uso de batería por app: {err}"); }
        }
        log.ranking(now - 23 * 3600, now).into_iter()
            .filter(|(app, _)| app != SYSTEM).take(3).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn battery_process_fields_handle_spaces_and_parentheses() {
        let raw = "17 (test ) worker) S 12 5 6 7 8 9 10 11 12 13 23 60 16 17 18 19 20 21 456 23";
        let p = process_stat(raw).unwrap();
        assert_eq!((p.parent, p.ticks, p.started), (12, 83, 456));
    }

    #[test]
    fn battery_estimate_groups_children_excludes_reused_pids_and_preserves_energy() {
        let now = Instant::now();
        let snapshot = |n: u64| Snapshot {
            ts: 60 * n as i64,
            clock: now + Duration::from_secs(60 * n),
            watts: Some(6.0),
            energy: Some(500_000 - n * 50_000),
            total: n * 1000,
            processes: HashMap::from([
                (10, Process { parent: 1, started: 1, ticks: n * 100, app: Some("A".into()) }),
                (11, Process { parent: 10, started: 2, ticks: n * 50, app: None }),
                (12, Process { parent: 1, started: 3 + n, ticks: n * 400, app: Some("B".into()) }),
            ]),
        };
        let mut next = snapshot(1);
        let old = snapshot(0);
        let amounts = next.estimate(&old).unwrap();
        assert_eq!(amounts["A"], 7500);
        assert!(!amounts.contains_key("B"));
        assert_eq!(amounts.values().sum::<u64>(), 50_000);
        next.energy = old.energy;
        assert!(next.estimate(&old).is_none());
        next.energy = None;
        assert_eq!(next.estimate(&old).unwrap().values().sum::<u64>(), 100_000);
        next.ts += 600;
        assert!(next.estimate(&old).is_none());
    }

    #[test]
    #[ignore = "Requiere un equipo funcionando con batería"]
    fn battery_app_hardware_smoke() {
        let pack = malus_de_common::battery::read().unwrap();
        assert!(!pack.plugged);
        let index = malus_de_common::apps::index_applications().into_iter()
            .flat_map(|entry| {
                let name = entry.name;
                entry.matchers.into_iter().map(move |id| (id, name.clone()))
            }).collect();
        let now = || malus_de_common::usage::Moment::now().unix;
        let first = collect(now(), &pack, &index).unwrap();
        assert!(first.processes.contains_key(&std::process::id()));
        for _ in 0..6 {
            std::thread::sleep(Duration::from_secs(3));
            let pack = malus_de_common::battery::read().unwrap();
            assert!(!pack.plugged);
            let second = collect(now(), &pack, &index).unwrap();
            if let Some(estimate) = second.estimate(&first) {
                let spent: u64 = estimate.values().sum();
                println!("{} aplicaciones con estimación, {} µWh en total",
                    estimate.len().saturating_sub(1), spent);
                assert!(spent > 0);
                return;
            }
        }
        panic!("No se registró descarga en la muestra");
    }
}
