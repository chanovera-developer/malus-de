//! Contadores de fluidez del bucle DRM (ADR 0027): cuántos fotogramas se dibujan, cuánta CPU
//! cuestan y cuánto se queda ocupado el bucle. Los lee `malus-de-ctl frame-stats`.
//!
//! Están siempre activos: cuestan dos lecturas de reloj por vuelta del bucle.

use malus_de_common::ipc::FrameStats;
use std::time::{Duration, Instant};

/// Ancho de cada casilla del histograma de CPU por fotograma.
const BUCKET: Duration = Duration::from_micros(100);
/// Hasta 100 ms; lo que pase de ahí cae en la última casilla.
const BUCKETS: usize = 1000;
/// Refrescos que puede tardar un fotograma en llegar a la pantalla antes de contarlo como tarde.
const LATE_AFTER_REFRESHES: f64 = 1.5;

pub struct FrameRecorder {
    since: Instant,
    histogram: Vec<u32>,
    frames: u64,
    late_frames: u64,
    cpu_max: Duration,
    longest_block: Duration,
    /// CPU consumida por el hilo del bucle al empezar la vuelta actual.
    iteration_cpu: Duration,
    /// Momento en que terminó la espera de eventos de la vuelta actual.
    work_started: Option<Instant>,
    presented: bool,
    glass_reused: u64,
    glass_drawn: u64,
}

impl Default for FrameRecorder {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            histogram: vec![0; BUCKETS],
            frames: 0,
            late_frames: 0,
            cpu_max: Duration::ZERO,
            longest_block: Duration::ZERO,
            iteration_cpu: thread_cpu_time(),
            work_started: None,
            presented: false,
            glass_reused: 0,
            glass_drawn: 0,
        }
    }
}

impl FrameRecorder {
    /// Límite entre dos vueltas del bucle: contabiliza la que acaba de terminar.
    pub fn next_iteration(&mut self) {
        let cpu_now = thread_cpu_time();
        // La CPU incluye los manejadores de entrada, que corren durante la espera de eventos; el
        // tiempo real cubre lo que bloquea sin gastar CPU, como leer del disco.
        let cpu = cpu_now.saturating_sub(self.iteration_cpu);
        let work = self.work_started.take().map_or(Duration::ZERO, |t| t.elapsed());
        self.iteration_cpu = cpu_now;
        let presented = std::mem::take(&mut self.presented);
        self.record_iteration(cpu, work, presented);
    }

    /// Terminó la espera de eventos y empieza el trabajo de la vuelta.
    pub fn work_begins(&mut self) {
        self.work_started = Some(Instant::now());
    }

    /// Se entregó un fotograma a la pantalla en esta vuelta.
    pub fn frame_presented(&mut self) {
        self.presented = true;
    }

    /// Un fotograma llegó a la pantalla `latency` después de entregarlo.
    pub fn frame_shown(&mut self, latency: Duration, refresh: Duration) {
        if latency > refresh.mul_f64(LATE_AFTER_REFRESHES) {
            self.late_frames += 1;
        }
    }

    /// Cristales copiados de lo guardado y dibujados en un fotograma.
    pub fn glass(&mut self, (reused, drawn): (u64, u64)) {
        self.glass_reused += reused;
        self.glass_drawn += drawn;
    }

    fn record_iteration(&mut self, cpu: Duration, work: Duration, presented: bool) {
        self.longest_block = self.longest_block.max(cpu).max(work);
        if presented {
            self.frames += 1;
            self.cpu_max = self.cpu_max.max(cpu);
            let bucket = (cpu.as_micros() / BUCKET.as_micros()) as usize;
            self.histogram[bucket.min(BUCKETS - 1)] += 1;
        }
    }

    fn percentile_ms(&self, fraction: f64) -> f32 {
        let target = (self.frames as f64 * fraction).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (idx, count) in self.histogram.iter().enumerate() {
            seen += u64::from(*count);
            if seen >= target {
                return ms(BUCKET * (idx as u32 + 1)).min(ms(self.cpu_max));
            }
        }
        0.0
    }

    /// Devuelve lo medido desde la consulta anterior y empieza de cero.
    pub fn take(&mut self) -> FrameStats {
        let stats = FrameStats {
            interval_ms: self.since.elapsed().as_millis() as u64,
            frames: self.frames,
            late_frames: self.late_frames,
            cpu_p50_ms: self.percentile_ms(0.50),
            cpu_p95_ms: self.percentile_ms(0.95),
            cpu_max_ms: ms(self.cpu_max),
            longest_block_ms: ms(self.longest_block),
            glass_reused: std::mem::take(&mut self.glass_reused),
            glass_drawn: std::mem::take(&mut self.glass_drawn),
        };
        self.since = Instant::now();
        self.histogram.fill(0);
        self.frames = 0;
        self.late_frames = 0;
        self.cpu_max = Duration::ZERO;
        self.longest_block = Duration::ZERO;
        stats
    }
}

fn ms(duration: Duration) -> f32 {
    duration.as_secs_f32() * 1000.0
}

fn thread_cpu_time() -> Duration {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn millis(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn percentiles_cover_only_iterations_with_a_frame() {
        let mut rec = FrameRecorder::default();
        for _ in 0..90 {
            rec.record_iteration(millis(2), millis(3), true);
        }
        for _ in 0..10 {
            rec.record_iteration(millis(20), millis(21), true);
        }
        rec.record_iteration(millis(1), millis(400), false);
        let stats = rec.take();
        assert_eq!(stats.frames, 100);
        assert!((stats.cpu_p50_ms - 2.1).abs() < 0.01, "{stats:?}");
        assert!((stats.cpu_p95_ms - 20.0).abs() < 0.11, "{stats:?}");
        assert!((stats.cpu_max_ms - 20.0).abs() < 0.01);
        // El bloqueo más largo cuenta también las vueltas que no dibujan.
        assert!((stats.longest_block_ms - 400.0).abs() < 0.01);
    }

    #[test]
    fn taking_the_stats_starts_over_and_survives_extremes() {
        let mut rec = FrameRecorder::default();
        assert_eq!(rec.take().cpu_p95_ms, 0.0);
        rec.record_iteration(Duration::from_secs(5), Duration::ZERO, true);
        rec.frame_shown(millis(17), millis(16));
        rec.frame_shown(millis(33), millis(16));
        let stats = rec.take();
        assert_eq!((stats.frames, stats.late_frames), (1, 1));
        assert!(stats.cpu_p50_ms >= 100.0);
        assert_eq!(rec.take().frames, 0);
    }
}
