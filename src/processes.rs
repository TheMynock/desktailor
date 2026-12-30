//! The process list behind the task manager window: every process with its
//! name, PID, CPU share and private memory use. A small background thread
//! samples the list about once a second while the window is open.
//!
//! One `NtQuerySystemInformation` call returns the whole list. The memory
//! figure is the private working set, the same number Windows Task Manager
//! shows in its Memory column. The CPU share is the time the process used
//! since the last sample, over the time that passed and the number of cores.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, UNICODE_STRING};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};

/// One process: its name, PID, CPU share (percent of all cores) and private
/// working set in bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub memory: u64,
}

/// One sample of the process list, with a number that grows with each sample.
#[derive(Clone)]
pub struct Sample {
    pub serial: u64,
    pub procs: Vec<ProcInfo>,
}

/// The newest sample and the thread that makes them.
pub struct Sampler {
    latest: Arc<Mutex<Option<Sample>>>,
    stop: Arc<AtomicBool>,
    _thread: Option<JoinHandle<()>>,
}

impl Sampler {
    /// Start sampling now. The first sample has no CPU share yet; it arrives
    /// after the second sample, about one second later.
    pub fn start() -> Sampler {
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let latest = latest.clone();
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("desktailor-processes".into())
                .spawn(move || {
                    let cores = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(1);
                    let mut prev = HashMap::new();
                    let mut last: Option<Instant> = None;
                    let mut serial = 0u64;
                    loop {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        let now = Instant::now();
                        let elapsed = last.map(|t| now.duration_since(t).as_secs_f64());
                        let procs = sample_all(&mut prev, elapsed, cores);
                        serial += 1;
                        *latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(Sample {
                            serial,
                            procs,
                        });
                        last = Some(now);
                        // Sleep in short steps, so the thread stops soon after
                        // the window closes.
                        for _ in 0..20 {
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                })
                .ok()
        };
        Sampler {
            latest,
            stop,
            _thread: thread,
        }
    }

    /// The newest sample, when one has been made.
    pub fn latest(&self) -> Option<Sample> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The start of `SYSTEM_PROCESS_INFORMATION`, in the 64-bit layout. The
/// fields we read end at `UniqueProcessId`; the record continues after it.
#[repr(C)]
#[derive(Clone, Copy)]
struct SystemProcessInfo {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    unique_process_id: usize,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        class: u32,
        info: *mut c_void,
        len: u32,
        ret: *mut u32,
    ) -> i32;
}

/// Read the process list through `NtQuerySystemInformation`. `prev` holds the
/// CPU ticks of the last sample; it is replaced with this sample's ticks.
/// `elapsed` is the seconds since the last sample, or None on the first one.
pub fn sample_all(
    prev: &mut HashMap<u32, u64>,
    elapsed: Option<f64>,
    cores: usize,
) -> Vec<ProcInfo> {
    const TICKS_PER_SEC: f64 = 10_000_000.0;
    const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
    let mut size = 256 * 1024usize;
    let mut buf: Vec<u64>;
    loop {
        buf = vec![0u64; size.div_ceil(8)];
        let mut needed = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION_CLASS,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut needed,
            )
        };
        if status == 0 {
            break;
        }
        if status as u32 == STATUS_INFO_LENGTH_MISMATCH && size < 8 * 1024 * 1024 {
            size = (needed as usize).max(size * 2).min(8 * 1024 * 1024);
            continue;
        }
        return Vec::new();
    }
    let base = buf.as_ptr() as *const u8;
    let total = buf.len() * 8;
    let cores = cores.max(1);
    let mut next: HashMap<u32, u64> = HashMap::new();
    let mut list: Vec<ProcInfo> = Vec::new();
    let mut offset = 0usize;
    while offset + std::mem::size_of::<SystemProcessInfo>() <= total {
        let rec = unsafe { std::ptr::read_unaligned(base.add(offset) as *const SystemProcessInfo) };
        let step = rec.next_entry_offset as usize;
        let pid = rec.unique_process_id as u32;
        let name = if rec.image_name.Buffer.0.is_null() || rec.image_name.Length == 0 {
            String::new()
        } else {
            let units = unsafe {
                std::slice::from_raw_parts(
                    rec.image_name.Buffer.0,
                    rec.image_name.Length as usize / 2,
                )
            };
            String::from_utf16_lossy(units)
        };
        if pid != 0 && !name.is_empty() {
            let ticks = rec.user_time.max(0) as u64 + rec.kernel_time.max(0) as u64;
            let mut cpu = 0.0f32;
            if let Some(elapsed) = elapsed {
                if elapsed > 0.05 {
                    if let Some(old) = prev.get(&pid) {
                        let delta = ticks.saturating_sub(*old) as f64 / TICKS_PER_SEC;
                        cpu = (delta / (elapsed * cores as f64) * 100.0).clamp(0.0, 100.0) as f32;
                    }
                }
            }
            next.insert(pid, ticks);
            list.push(ProcInfo {
                pid,
                name,
                cpu,
                memory: rec.working_set_private_size.max(0) as u64,
            });
        }
        if step == 0 || offset + step >= total {
            break;
        }
        offset += step;
    }
    *prev = next;
    list
}

/// The full file path of one process, read when the window needs it. Empty
/// for a process Windows does not let us open.
pub fn path_of(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let text = if QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
            && len > 0
        {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        };
        let _ = CloseHandle(handle);
        text
    }
}

/// End one process. A process that runs as administrator fails with an error
/// that the caller shows.
pub fn end(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Err("this process cannot be ended".into());
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| windows_error(&e))?;
        let result = TerminateProcess(handle, 1).map_err(|e| windows_error(&e));
        let _ = CloseHandle(handle);
        result
    }
}

/// A short reason from a Windows error, without the "os error" code suffix.
fn windows_error(e: &windows::core::Error) -> String {
    let text = e.message();
    let trimmed = text.trim_end_matches('.');
    if trimmed.is_empty() {
        format!("{e}")
    } else {
        trimmed.to_string()
    }
}

/// The share of physical memory in use now, as Windows Task Manager shows
/// it. The sum of the process rows is lower than this, because the rows hold
/// only private memory and leave out shared and system memory.
pub fn memory_used_percent() -> f64 {
    unsafe {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut status).is_ok() && status.ullTotalPhys > 0 {
            status.ullTotalPhys.saturating_sub(status.ullAvailPhys) as f64
                / status.ullTotalPhys as f64
                * 100.0
        } else {
            0.0
        }
    }
}

/// The rows the window shows: the processes whose name matches `filter`, in
/// the order of the column. `column`: 0 name, 1 PID, 2 CPU, 3 memory.
pub fn view(procs: &[ProcInfo], filter: &str, column: u8, desc: bool) -> Vec<ProcInfo> {
    let needle = filter.trim().to_lowercase();
    let mut out: Vec<ProcInfo> = procs
        .iter()
        .filter(|p| needle.is_empty() || p.name.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let ord = match column {
            0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            1 => a.pid.cmp(&b.pid),
            3 => a.memory.cmp(&b.memory),
            _ => a
                .cpu
                .partial_cmp(&b.cpu)
                .unwrap_or(std::cmp::Ordering::Equal),
        };
        let ord = if desc { ord.reverse() } else { ord };
        ord.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    out
}

/// Memory use as the window shows it: megabytes with one decimal.
pub fn format_memory(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// The line at the foot of the window: process count, total CPU and the share
/// of the machine's memory in use now.
pub fn summary(procs: &[ProcInfo], memory_percent: f64) -> String {
    let cpu: f32 = procs
        .iter()
        .map(|p| p.cpu)
        .sum::<f32>()
        .clamp(0.0, 100.0);
    format!(
        "Processes: {}   CPU: {:.1}%   Memory: {:.1}%",
        procs.len(),
        cpu,
        memory_percent.clamp(0.0, 100.0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, cpu: f32, memory: u64) -> ProcInfo {
        ProcInfo {
            pid,
            name: name.into(),
            cpu,
            memory,
        }
    }

    #[test]
    fn view_filters_by_name() {
        let list = [
            proc(10, "chrome.exe", 5.0, 400),
            proc(20, "notepad.exe", 1.0, 100),
            proc(30, "explorer.exe", 0.5, 300),
        ];
        let all = view(&list, "", 2, true);
        assert_eq!(all.len(), 3);
        let chrome = view(&list, "CHROME", 2, true);
        assert_eq!(chrome.len(), 1);
        assert_eq!(chrome[0].pid, 10);
        assert!(view(&list, "nothing-matches", 2, true).is_empty());
    }

    #[test]
    fn view_sorts_by_each_column_both_ways() {
        let list = [
            proc(30, "b.exe", 5.0, 400),
            proc(10, "c.exe", 1.0, 100),
            proc(20, "a.exe", 9.0, 300),
        ];
        let names = view(&list, "", 0, false);
        assert_eq!(
            names.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["a.exe", "b.exe", "c.exe"]
        );
        let pids = view(&list, "", 1, false);
        assert_eq!(pids.iter().map(|p| p.pid).collect::<Vec<_>>(), [10, 20, 30]);
        let cpu = view(&list, "", 2, true);
        assert_eq!(cpu.iter().map(|p| p.pid).collect::<Vec<_>>(), [20, 30, 10]);
        let mem = view(&list, "", 3, true);
        assert_eq!(mem.iter().map(|p| p.pid).collect::<Vec<_>>(), [30, 20, 10]);
        let mem_low = view(&list, "", 3, false);
        assert_eq!(
            mem_low.iter().map(|p| p.pid).collect::<Vec<_>>(),
            [10, 20, 30]
        );
    }

    #[test]
    fn sample_lists_this_process() {
        let mut prev = HashMap::new();
        let first = sample_all(&mut prev, None, 1);
        assert!(first.len() > 10, "only {} processes", first.len());
        let me = std::process::id();
        let mine = first
            .iter()
            .find(|p| p.pid == me)
            .expect("this process in the list");
        assert!(mine.name.to_lowercase().ends_with(".exe"));
        assert!(mine.memory > 0);
        assert_eq!(mine.cpu, 0.0);
        let second = sample_all(&mut prev, Some(0.5), 1);
        let mine2 = second.iter().find(|p| p.pid == me).unwrap();
        assert!(mine2.cpu >= 0.0 && mine2.cpu <= 100.0);
        let path = path_of(me);
        let exe = std::env::current_exe().unwrap();
        assert!(
            path.eq_ignore_ascii_case(&exe.to_string_lossy()),
            "{path} vs {exe:?}"
        );
    }

    #[test]
    fn memory_text_and_summary() {
        assert_eq!(format_memory(0), "0.0 MB");
        assert_eq!(format_memory(1024 * 1024), "1.0 MB");
        assert_eq!(format_memory(512 * 1024 * 1024 / 2), "256.0 MB");
        let list = [
            proc(10, "a.exe", 2.5, 100 * 1024 * 1024),
            proc(20, "b.exe", 1.5, 100 * 1024 * 1024),
        ];
        let text = summary(&list, 40.24);
        assert_eq!(text, "Processes: 2   CPU: 4.0%   Memory: 40.2%");
        // Out-of-range values are held to 0..100.
        assert_eq!(
            summary(&list, -1.0),
            "Processes: 2   CPU: 4.0%   Memory: 0.0%"
        );
        assert_eq!(
            summary(&list, 120.0),
            "Processes: 2   CPU: 4.0%   Memory: 100.0%"
        );
    }
}
