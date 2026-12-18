//! Optional read-only host resource snapshot (`protocol/machine-resources.md`).
use serde::{Deserialize, Serialize};

pub const MACHINE_RESOURCES: &str = "machine.resources";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineResources {
    pub sampled_at_unix_ms: u64,
    pub sample_age_ms: u64,
    pub cpu_percent: Option<f32>,
    pub cpu_count: Option<u32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_measurements_remain_unknown_not_zero() {
        let sample = MachineResources {
            sampled_at_unix_ms: 1, sample_age_ms: 0, cpu_percent: None,
            cpu_count: Some(8), memory_used_bytes: None, memory_total_bytes: None,
        };
        let value = serde_json::to_value(&sample).unwrap();
        assert!(value["cpu_percent"].is_null());
        assert!(value["memory_used_bytes"].is_null());
        assert_eq!(serde_json::from_value::<MachineResources>(value).unwrap(), sample);
    }
}
