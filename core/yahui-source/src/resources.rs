//! Demand-driven sampler shared by all connections to this source process.
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use yahui_protocol::resources::MachineResources;

const CACHE: Duration = Duration::from_secs(2);
const MAX_GAP: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Sampler {
    system: sysinfo::System,
    last: Option<(Instant, MachineResources)>,
}

fn cpu_ready(previous: Option<Instant>, now: Instant) -> bool {
    previous.is_some_and(|p| now.duration_since(p) <= MAX_GAP)
}

impl Sampler {
    fn read(&mut self, now: Instant) -> MachineResources {
        if let Some((at, sample)) = &self.last {
            if now.duration_since(*at) < CACHE {
                let mut cached = sample.clone();
                cached.sample_age_ms = now.duration_since(*at).as_millis() as u64;
                return cached;
            }
        }
        let ready = cpu_ready(self.last.as_ref().map(|(at, _)| *at), now);
        self.system.refresh_cpu_usage();
        self.system.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_ram());
        let total = self.system.total_memory();
        let cores = self.system.cpus().len();
        let cpu = self.system.global_cpu_usage();
        let sample = MachineResources {
            sampled_at_unix_ms: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
            sample_age_ms: 0,
            cpu_percent: (ready && cores > 0 && cpu.is_finite()).then(|| cpu.clamp(0., 100.)),
            cpu_count: (cores > 0).then_some(cores as u32),
            memory_used_bytes: (total > 0).then(|| self.system.used_memory().min(total)),
            memory_total_bytes: (total > 0).then_some(total),
        };
        self.last = Some((now, sample.clone()));
        sample
    }
}

pub async fn read() -> Result<MachineResources, tokio::task::JoinError> {
    // The blocking OS calls never run on a connection's async executor.
    // No shell, subprocess, agent config or transcript is consulted.
    tokio::task::spawn_blocking(|| {
        static SAMPLER: OnceLock<Mutex<Sampler>> = OnceLock::new();
        let mut sampler = SAMPLER.get_or_init(|| Mutex::new(Sampler::default())).lock().unwrap();
        sampler.read(Instant::now())
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_sample_and_sampling_gaps_do_not_claim_zero_cpu() {
        let now = Instant::now();
        assert!(!cpu_ready(None, now));
        assert!(cpu_ready(Some(now), now + CACHE));
        assert!(!cpu_ready(Some(now), now + MAX_GAP + Duration::from_millis(1)));
    }
    #[test]
    fn concurrent_readers_reuse_a_sample_and_preserve_its_age() {
        let now = Instant::now();
        let fixture = MachineResources {
            sampled_at_unix_ms: 42, sample_age_ms: 0, cpu_percent: Some(25.),
            cpu_count: Some(8), memory_used_bytes: Some(4), memory_total_bytes: Some(16),
        };
        let mut sampler = Sampler { system: sysinfo::System::new(), last: Some((now, fixture.clone())) };
        let cached = sampler.read(now + Duration::from_millis(1500));
        assert_eq!(cached.sample_age_ms, 1500);
        assert_eq!(cached.cpu_percent, fixture.cpu_percent);
        assert_eq!(cached.sampled_at_unix_ms, 42);
        assert_eq!(sampler.last.as_ref().unwrap().0, now);
    }
}
