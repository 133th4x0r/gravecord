//! A breakdown of the process's memory, written to a file every minute when the app is started with `--mem-report`
//! (or `GRAVECORD_MEM_REPORT=1`): the process counters, the heaps, the address space by kind, and what each cache and
//! store holds (`ui::mem_report`). It names no account, person, server or message: only counts and bytes.
//!
//! Each row says how it was counted: `exact` (the bytes the container holds, counted by the container), `estimate`
//! (a close measure, such as the length of a serialized body), `shallow` (elements at their own size, without the
//! strings and lists they point to) or `count` (elements only).

use crate::mem_size::Size;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

/// How often the report is written.
pub(crate) const PERIOD: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Accuracy {
    Exact,
    Estimate,
    Shallow,
    Count,
}

impl Accuracy {
    fn label(self) -> &'static str {
        match self {
            Accuracy::Exact => "exact",
            Accuracy::Estimate => "estimate",
            Accuracy::Shallow => "shallow",
            Accuracy::Count => "count",
        }
    }
}

/// One cache or store of the report.
pub(crate) struct Row {
    pub name: &'static str,
    pub size: Size,
    pub accuracy: Accuracy,
}

/// Where the report goes when it was asked for: `mem-report.txt` in the app's data folder.
pub(crate) fn requested_path() -> Option<PathBuf> {
    let asked = std::env::args().any(|arg| arg == "--mem-report")
        || std::env::var("GRAVECORD_MEM_REPORT").as_deref() == Ok("1");
    if !asked {
        return None;
    }
    // The reports count their seconds from here, which is when the main window opened.
    uptime_secs();
    Some(crate::storage::data_dir()?.join("mem-report.txt"))
}

/// Appends one report to `path`.
pub(crate) fn write(path: &std::path::Path, rows: &[Row], unfocused: bool) {
    let text = render(&process(), rows, unfocused, uptime_secs());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

fn uptime_secs() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}

/// The process as the system sees it, in bytes.
#[derive(Default, Debug)]
pub(crate) struct Process {
    pub working_set: u64,
    pub private: u64,
    pub peak_private: u64,
    /// Bytes the process heaps have committed and handed out (`HeapSummary`), the Rust heap among them.
    pub heap_committed: u64,
    pub heap_allocated: u64,
    /// Committed address space by kind.
    pub image: u64,
    pub mapped: u64,
    pub private_committed: u64,
    /// Private committed allocations (by allocation base) by size: at least 16 MiB, 1 to 16 MiB, 256 KiB to 1 MiB,
    /// smaller; count and bytes each.
    pub private_by_size: [Size; 4],
    pub threads: usize,
}

fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / 1_048_576.)
}

/// The text of one report.
pub(crate) fn render(process: &Process, rows: &[Row], unfocused: bool, uptime: u64) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "== memory report, {uptime} s after the window opened, window {}\n",
        if unfocused { "unfocused" } else { "focused" }
    ));
    out.push_str(&format!(
        "process: private {} (peak {}), working set {}, threads {}\n",
        mib(process.private),
        mib(process.peak_private),
        mib(process.working_set),
        process.threads
    ));
    out.push_str(&format!(
        "heaps (exact): committed {}, allocated {}, committed but free {}\n",
        mib(process.heap_committed),
        mib(process.heap_allocated),
        mib(process
            .heap_committed
            .saturating_sub(process.heap_allocated))
    ));
    out.push_str(&format!(
        "address space (exact): images {}, mapped {}, private {}\n",
        mib(process.image),
        mib(process.mapped),
        mib(process.private_committed)
    ));
    let labels = [">=16MiB", "1-16MiB", "256KiB-1MiB", "<256KiB"];
    let by_size: Vec<String> = labels
        .iter()
        .zip(process.private_by_size.iter())
        .map(|(label, size)| format!("{label} {} in {}", mib(size.bytes as u64), size.items))
        .collect();
    out.push_str(&format!(
        "private allocations by size (exact): {}\n",
        by_size.join(", ")
    ));
    let mut counted = 0u64;
    for row in rows {
        counted += row.size.bytes as u64;
        out.push_str(&format!(
            "  {:<32} {:>8} items {:>12} ({})\n",
            row.name,
            row.size.items,
            mib(row.size.bytes as u64),
            row.accuracy.label()
        ));
    }
    out.push_str(&format!(
        "counted above: {}; heap allocated but not counted: {}; private outside the heaps: {}\n\n",
        mib(counted),
        mib(process.heap_allocated.saturating_sub(counted)),
        mib(process.private.saturating_sub(process.heap_committed))
    ));
    out
}

#[cfg(windows)]
pub(crate) fn process() -> Process {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows::Win32::System::Memory::{
        GetProcessHeaps, HEAP_SUMMARY, HeapSummary, MEM_COMMIT, MEM_IMAGE, MEM_MAPPED,
        MEMORY_BASIC_INFORMATION, VirtualQuery,
    };
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};

    let mut process = Process::default();
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    if unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) }.is_ok() {
        process.working_set = counters.WorkingSetSize as u64;
        // The pagefile usage of a process is its private (committed) bytes.
        process.private = counters.PagefileUsage as u64;
        process.peak_private = counters.PeakPagefileUsage as u64;
    }

    let mut heaps = vec![HANDLE::default(); 64];
    let count = unsafe { GetProcessHeaps(&mut heaps) } as usize;
    for heap in heaps.iter().take(count.min(heaps.len())) {
        let mut summary = HEAP_SUMMARY {
            cb: std::mem::size_of::<HEAP_SUMMARY>() as u32,
            ..Default::default()
        };
        if unsafe { HeapSummary(*heap, 0, &mut summary) }.as_bool() {
            process.heap_committed += summary.cbCommitted as u64;
            process.heap_allocated += summary.cbAllocated as u64;
        }
    }

    // Private committed bytes by allocation, so a few large blocks (graphics driver heaps, big buffers) show apart
    // from the many small ones.
    let mut private_blocks: std::collections::HashMap<usize, u64> = Default::default();
    let mut address = 0usize;
    loop {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        let read = unsafe {
            VirtualQuery(
                Some(address as *const _),
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if read == 0 {
            break;
        }
        if info.State == MEM_COMMIT {
            let size = info.RegionSize as u64;
            if info.Type == MEM_IMAGE {
                process.image += size;
            } else if info.Type == MEM_MAPPED {
                process.mapped += size;
            } else {
                process.private_committed += size;
                *private_blocks
                    .entry(info.AllocationBase as usize)
                    .or_default() += size;
            }
        }
        let next = (info.BaseAddress as usize).saturating_add(info.RegionSize);
        if next <= address {
            break;
        }
        address = next;
    }
    process.private_by_size = by_size(private_blocks.values().copied());

    let own = unsafe { GetCurrentProcessId() };
    if let Ok(snapshot) = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) } {
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
        while more {
            if entry.th32OwnerProcessID == own {
                process.threads += 1;
            }
            more = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
        }
        let _ = unsafe { CloseHandle(snapshot) };
    }
    process
}

#[cfg(not(windows))]
pub(crate) fn process() -> Process {
    Process::default()
}

/// Allocation sizes sorted into the report's four classes.
fn by_size(blocks: impl Iterator<Item = u64>) -> [Size; 4] {
    let mut classes = [Size::default(); 4];
    for bytes in blocks {
        let class = match bytes {
            16_777_216.. => 0,
            1_048_576..16_777_216 => 1,
            262_144..1_048_576 => 2,
            _ => 3,
        };
        classes[class].add(1, bytes as usize);
    }
    classes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocations_fall_into_their_size_class() {
        let classes = by_size([20 << 20, 2 << 20, 512 << 10, 4096, 16 << 20].into_iter());
        assert_eq!(
            classes[0],
            Size {
                items: 2,
                bytes: (20 << 20) + (16 << 20)
            }
        );
        assert_eq!(
            classes[1],
            Size {
                items: 1,
                bytes: 2 << 20
            }
        );
        assert_eq!(
            classes[2],
            Size {
                items: 1,
                bytes: 512 << 10
            }
        );
        assert_eq!(
            classes[3],
            Size {
                items: 1,
                bytes: 4096
            }
        );
    }

    #[test]
    fn the_report_names_rows_and_what_is_left_over() {
        let process = Process {
            private: 300 << 20,
            heap_committed: 120 << 20,
            heap_allocated: 100 << 20,
            ..Default::default()
        };
        let rows = [Row {
            name: "images.decoded",
            size: Size {
                items: 3,
                bytes: 40 << 20,
            },
            accuracy: Accuracy::Exact,
        }];
        let text = render(&process, &rows, true, 61);
        assert!(text.contains("61 s after the window opened, window unfocused"));
        assert!(text.contains("images.decoded"));
        assert!(text.contains("(exact)"));
        assert!(text.contains("heap allocated but not counted: 60.0 MiB"));
        assert!(text.contains("private outside the heaps: 180.0 MiB"));
    }
}
