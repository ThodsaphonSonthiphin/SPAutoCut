//! Host memory: the decoded-frame budget scales with the machine's physical RAM.
//!
//! No `unsafe` and no OS FFI (ADR 0001 keeps those to media APIs and thread priority): Linux reads
//! `/proc/meminfo`, macOS asks `/usr/sbin/sysctl -n hw.memsize` once at startup. Other systems
//! report nothing and keep the 1 GiB base budget.

/// The host's total physical memory in bytes, if the system says.
#[cfg(target_os = "linux")]
pub fn total_physical_memory() -> Option<u64> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// The host's total physical memory in bytes, if the system says.
#[cfg(target_os = "macos")]
pub fn total_physical_memory() -> Option<u64> {
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_memsize(&String::from_utf8_lossy(&out.stdout))
}

/// The host's total physical memory in bytes: not asked on this system.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn total_physical_memory() -> Option<u64> {
    None
}

/// `MemTotal:` of a `/proc/meminfo` text, in bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_meminfo(content: &str) -> Option<u64> {
    let rest = content.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
    Some(kb.saturating_mul(1024))
}

/// The byte count `sysctl -n hw.memsize` prints; zero is no answer.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_memsize(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().filter(|&b| b > 0)
}

/// The decoded-frame budget (bytes) for a host with `total_bytes` of RAM: 1 GiB
/// ([`filmcraft_codecs::FRAME_BUDGET`]) below 14 GiB, 1.5 GiB from 14 GiB (16 GB machines, less
/// what the hardware and system keep), 2.5 GiB from 30 GiB (32 GB machines). 32-bit targets keep
/// 1 GiB.
pub fn default_frame_budget_for_ram(total_bytes: u64) -> usize {
    if usize::BITS <= 32 {
        return filmcraft_codecs::FRAME_BUDGET;
    }
    const GIB: u64 = 1 << 30;
    let budget: u64 = if total_bytes >= 30 * GIB {
        5 * (GIB / 2)
    } else if total_bytes >= 14 * GIB {
        3 * (GIB / 2)
    } else {
        GIB
    };
    usize::try_from(budget).unwrap_or(filmcraft_codecs::FRAME_BUDGET)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn ram_scaled_budget_calculations() {
        if usize::BITS <= 32 {
            assert_eq!(default_frame_budget_for_ram(32 * GIB), filmcraft_codecs::FRAME_BUDGET);
            return;
        }
        let gib = |g: f64| (g * GIB as f64) as u64;
        assert_eq!(default_frame_budget_for_ram(0), 1 << 30);
        assert_eq!(default_frame_budget_for_ram(8 * GIB), 1 << 30);
        assert_eq!(default_frame_budget_for_ram(gib(13.9)), 1 << 30);
        assert_eq!(default_frame_budget_for_ram(14 * GIB), 3 << 29);
        assert_eq!(default_frame_budget_for_ram(16 * GIB), 3 << 29);
        assert_eq!(default_frame_budget_for_ram(gib(29.9)), 3 << 29);
        assert_eq!(default_frame_budget_for_ram(30 * GIB), 5 << 29);
        assert_eq!(default_frame_budget_for_ram(128 * GIB), 5 << 29);
        assert_eq!(default_frame_budget_for_ram(u64::MAX), 5 << 29);
    }

    #[test]
    fn hostile_system_answers_give_no_size() {
        assert_eq!(parse_meminfo("MemTotal:       32768000 kB\nMemFree: 1 kB\n"), Some(32_768_000 * 1024));
        assert_eq!(parse_meminfo("MemFree: 1 kB\n"), None);
        assert_eq!(parse_meminfo("MemTotal: lots kB\n"), None);
        assert_eq!(parse_meminfo("MemTotal: 18446744073709551615 kB\n"), Some(u64::MAX));
        assert_eq!(parse_memsize("34359738368\n"), Some(32 * GIB));
        assert_eq!(parse_memsize("0\n"), None);
        assert_eq!(parse_memsize("-1"), None);
        assert_eq!(parse_memsize(""), None);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn this_host_reports_its_memory() {
        let total = total_physical_memory().expect("the host's RAM");
        assert!(total >= GIB, "{total} bytes");
    }
}
