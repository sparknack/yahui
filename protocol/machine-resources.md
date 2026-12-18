# Machine resources

`machine.resources` is an optional, read-only source RPC. Hubs forward it by
`machine_id`; no agent, terminal view or shell is involved. An older source
returns JSON-RPC method-not-found. Clients show “Unavailable” and back off;
this does not make the machine offline or require a catalog upgrade.

Request: `{"machine_id":"m_example"}`.

Response fields:

| Field | Meaning | GUI use |
| --- | --- | --- |
| `sampled_at_unix_ms` | Source sample time; not compared with the device clock | control: deduplicate cached samples |
| `sample_age_ms` | Monotonic age of this sample at response time | control: reject stale samples |
| `cpu_percent` | Aggregate busy CPU, 0–100 across all logical cores; null before the second sample or after a sampling gap | display: percentage and recent history |
| `cpu_count` | Logical core count, null when unavailable | display: details |
| `memory_used_bytes` | OS-reported used physical memory, not swap; Linux excludes reclaimable memory as reported by sysinfo | display: memory meter and details |
| `memory_total_bytes` | Physical memory visible to the source OS, not a per-process or container quota | display: denominator and details |

Missing measurements are null, never fabricated zeroes. CPU is an interval
average, not load average. Memory accounting follows the OS and need not equal
another OS's task manager. Samples are cached per source process for two seconds;
only CPU and RAM are refreshed, never the process list. There is no background
sampling when no client requests data. Sampling after a gap longer than ten
seconds re-primes CPU (null for that first sample).

The sidebar draws one quiet resource line per visible machine: CPU history
(up to 16 samples) and percentage, and a memory meter and percentage. Details
include memory used/total and logical cores. Narrow rows omit graphs before
truncating numbers. CPU >=75% and memory >=80% use warning colour; >=90% uses
critical colour. Text remains readable without colour. These are utilization
thresholds, not a diagnosis of system health or memory pressure.

Settings → Appearance → Sidebar has a persisted, per-device “Show machine CPU
and memory usage” switch (off by default). Turning it off removes the resource
views and cancels their polling tasks. Offline machines have no resource line;
reconnecting restores it only once the machine is reachable.

Visible, active views poll every two seconds with a three-second request limit;
failures back off to thirty seconds. Inactive, failed and expired
readings show a status instead of presenting old values as current. Resuming
clears the old graph. Switching machines never reuses another machine's data.
