//! Readings for the system monitor module: CPU, memory, disk, network, GPU
//! and battery. All reads are cheap Win32 calls; the GPU counters use PDH.
//!
//! The bar and its detail panel read one shared snapshot. A new snapshot is
//! taken at most once every three quarters of a second, so two bars that show
//! the module do not steal each other's rate deltas.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use windows::core::{w, BSTR, GUID, PCWSTR, PWSTR, VARIANT};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::WiFi::{
    wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST, WLAN_OPCODE_VALUE_TYPE,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W,
    PDH_FMT_DOUBLE, PDH_MORE_DATA,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{
    EnumProcesses, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetProcessTimes, GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::System::Wmi::{
    IWbemContext, IWbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};

/// Which parts of the monitor are turned on for a bar.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Parts {
    pub cpu: bool,
    pub memory: bool,
    pub disk: bool,
    pub network: bool,
    pub gpu: bool,
    pub battery: bool,
    /// The frame under the module.
    pub style: crate::config::FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

impl Default for Parts {
    fn default() -> Self {
        Parts {
            cpu: true,
            memory: true,
            disk: false,
            network: false,
            gpu: false,
            battery: true,
            style: crate::config::FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// The battery state Windows reports.
#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    /// Percent full, when Windows knows it.
    pub percent: Option<u8>,
    pub charging: bool,
    pub on_ac: bool,
    /// Seconds until empty, when Windows gives a number.
    pub seconds_left: Option<u32>,
}

/// One process in the busiest list: its name, its CPU share and its memory.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessUse {
    pub name: String,
    /// Percent of all cores, as Task Manager shows it.
    pub cpu: f32,
    /// Working set in bytes.
    pub memory: u64,
}

/// One set of readings from the machine.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu: Option<f32>,
    /// The use of each CPU core, in core order.
    pub cores: Vec<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    /// Physical memory free for use now.
    pub mem_avail: u64,
    /// Page file use and size.
    pub page_used: u64,
    pub page_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    pub disk_free: u64,
    /// Bytes per second, from the delta between two reads.
    pub net_down: f64,
    pub net_up: f64,
    /// Bytes received and sent since the last start of Windows.
    pub net_rx_total: u64,
    pub net_tx_total: u64,
    pub gpu: Option<f32>,
    pub gpu_memory: Option<u64>,
    pub battery: Option<Battery>,
    /// The busiest processes now, by CPU share then memory.
    pub top_processes: Vec<ProcessUse>,
    /// The network connection in use: the Wi-Fi name or the adapter name.
    pub net_name: Option<String>,
    /// The Wi-Fi signal quality, 0 to 100, for a Wi-Fi connection.
    pub net_signal: Option<u32>,
    /// The hottest thermal zone Windows reports, in degrees Celsius.
    pub temp: Option<f32>,
}

/// The last snapshot and the counters its rates came from.
struct Collector {
    snapshot: Snapshot,
    last: Option<Instant>,
    prev_cpu: Option<(u64, u64, u64)>,
    prev_cores: Vec<(i64, i64, i64)>,
    prev_net: Option<(u64, u64, Instant)>,
    gpu: Option<GpuCounters>,
    gpu_checked: bool,
    /// The CPU time of each process at the last process read.
    prev_procs: HashMap<u32, u64>,
    /// When the processes were last read.
    proc_at: Option<Instant>,
    /// The busiest processes at the last process read.
    top: Vec<ProcessUse>,
}

static COLLECTOR: Mutex<Option<Collector>> = Mutex::new(None);
/// The newest reading, refreshed by one background thread while at least one
/// monitor module is on a bar.
static LATEST: Mutex<Option<Snapshot>> = Mutex::new(None);
static USERS: AtomicUsize = AtomicUsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Read the counters, or reuse the last reading if it is under 750 ms old.
fn collect() -> Snapshot {
    let mut guard = COLLECTOR.lock().unwrap_or_else(|e| e.into_inner());
    let collector = guard.get_or_insert_with(|| Collector {
        snapshot: Snapshot::default(),
        last: None,
        prev_cpu: None,
        prev_cores: Vec::new(),
        prev_net: None,
        gpu: None,
        gpu_checked: false,
        prev_procs: HashMap::new(),
        proc_at: None,
        top: Vec::new(),
    });
    if let Some(last) = collector.last {
        if last.elapsed() < Duration::from_millis(750) {
            return collector.snapshot.clone();
        }
    }
    let snapshot = collector.read();
    collector.snapshot = snapshot.clone();
    collector.last = Some(Instant::now());
    snapshot
}

/// Start the shared sampler when the first monitor module starts. One thread
/// serves every bar, so the UI timers never touch the counters directly.
pub fn acquire() {
    if USERS.fetch_add(1, Ordering::SeqCst) == 0 {
        RUNNING.store(true, Ordering::SeqCst);
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::Builder::new()
            .name("officiumsera-monitor".into())
            .spawn(move || {
                while RUNNING.load(Ordering::SeqCst)
                    && GENERATION.load(Ordering::SeqCst) == generation
                {
                    let snapshot = collect();
                    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
                    // Sleep in short steps, so the thread stops soon after the
                    // last monitor module goes away.
                    for _ in 0..15 {
                        if !RUNNING.load(Ordering::SeqCst)
                            || GENERATION.load(Ordering::SeqCst) != generation
                        {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            })
            .ok();
    }
}

/// Stop the shared sampler when the last monitor module goes away.
pub fn release() {
    if USERS.fetch_sub(1, Ordering::SeqCst) == 1 {
        RUNNING.store(false, Ordering::SeqCst);
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
}

/// The newest reading. The UI thread only waits for a read if the background
/// thread has not finished its first one yet.
pub fn sample() -> Snapshot {
    if let Some(snapshot) = LATEST
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .cloned()
    {
        return snapshot;
    }
    let snapshot = collect();
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot.clone());
    snapshot
}

impl Collector {
    fn read(&mut self) -> Snapshot {
        let cpu = self.read_cpu();
        let cores = self.read_cores();
        let (mem_used, mem_total, mem_avail, page_used, page_total) = read_memory();
        let (disk_used, disk_total, disk_free) = read_disk();
        let net = read_net_totals();
        let now = Instant::now();
        let (net_down, net_up) = match (net, self.prev_net) {
            (Some((rx, tx)), Some((prev_rx, prev_tx, at))) => {
                let seconds = now.duration_since(at).as_secs_f64().max(0.001);
                (
                    rx.saturating_sub(prev_rx) as f64 / seconds,
                    tx.saturating_sub(prev_tx) as f64 / seconds,
                )
            }
            _ => (0.0, 0.0),
        };
        if let Some((rx, tx)) = net {
            self.prev_net = Some((rx, tx, now));
        }
        if !self.gpu_checked {
            self.gpu_checked = true;
            self.gpu = GpuCounters::new();
        }
        let (gpu, gpu_memory) = match &self.gpu {
            Some(counters) => counters.read(),
            None => (None, None),
        };
        let (net_rx_total, net_tx_total) = net.unwrap_or((0, 0));
        let top_processes = self.read_processes(cores.len().max(1));
        let (net_name, net_signal) = net_connection();
        let temp = temperature();
        Snapshot {
            cpu,
            cores,
            mem_used,
            mem_total,
            mem_avail,
            page_used,
            page_total,
            disk_used,
            disk_total,
            disk_free,
            net_down,
            net_up,
            net_rx_total,
            net_tx_total,
            gpu,
            gpu_memory,
            battery: read_battery(),
            top_processes,
            net_name,
            net_signal,
            temp,
        }
    }

    /// The busiest processes, read at most every 1.4 seconds so the shared
    /// sampler stays light. The CPU share is the time the process used since
    /// the last read, over the time that passed and the number of cores.
    fn read_processes(&mut self, cores: usize) -> Vec<ProcessUse> {
        const TICKS_PER_SEC: f64 = 10_000_000.0;
        let now = Instant::now();
        if let Some(at) = self.proc_at {
            if now.duration_since(at) < Duration::from_millis(1400) {
                return self.top.clone();
            }
        }
        let elapsed = self.proc_at.map(|at| now.duration_since(at).as_secs_f64());
        let mut pids = vec![0u32; 2048];
        let mut needed = 0u32;
        if unsafe { EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut needed) }
            .is_err()
        {
            return self.top.clone();
        }
        let count = ((needed as usize) / 4).min(pids.len());
        pids.truncate(count);
        let mut next: HashMap<u32, u64> = HashMap::new();
        let mut list: Vec<ProcessUse> = Vec::new();
        for pid in pids {
            if pid == 0 || pid == 4 {
                continue;
            }
            let Ok(handle) = (unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                    false,
                    pid,
                )
            }) else {
                continue;
            };
            let mut creation = FILETIME::default();
            let mut exit = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            let cpu_ticks = unsafe {
                GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
            }
            .ok()
            .map(|_| filetime_ticks(kernel) + filetime_ticks(user));
            let mut name = String::new();
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            if unsafe {
                QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_FORMAT(0),
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
            }
            .is_ok()
                && len > 0
            {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                name = path
                    .rsplit(['\\', '/'])
                    .next()
                    .unwrap_or(path.as_str())
                    .to_string();
            }
            let mut counters = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            let mut memory = 0u64;
            if unsafe { K32GetProcessMemoryInfo(handle, &mut counters, counters.cb) }.as_bool() {
                memory = counters.WorkingSetSize as u64;
            }
            let _ = unsafe { CloseHandle(handle) };
            if name.is_empty() {
                continue;
            }
            let mut cpu = 0.0f32;
            if let (Some(ticks), Some(elapsed)) = (cpu_ticks, elapsed) {
                if elapsed > 0.05 {
                    if let Some(prev) = self.prev_procs.get(&pid) {
                        let delta = ticks.saturating_sub(*prev) as f64 / TICKS_PER_SEC;
                        cpu = (delta / (elapsed * cores as f64) * 100.0) as f32;
                    }
                }
            }
            if let Some(ticks) = cpu_ticks {
                next.insert(pid, ticks);
            }
            // Idle processes with almost no memory are not worth a row.
            if memory < 512 * 1024 && cpu < 0.5 {
                continue;
            }
            list.push(ProcessUse { name, cpu, memory });
        }
        self.prev_procs = next;
        self.proc_at = Some(now);
        list.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.memory.cmp(&a.memory))
        });
        list.truncate(3);
        self.top = list;
        self.top.clone()
    }

    /// The use of each CPU core, from the change in its times since the last
    /// read.
    fn read_cores(&mut self) -> Vec<f32> {
        let mut buf = vec![CoreTimes::default(); 256];
        let mut bytes = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                8,
                buf.as_mut_ptr().cast(),
                (buf.len() * std::mem::size_of::<CoreTimes>()) as u32,
                &mut bytes,
            )
        };
        if status != 0 {
            self.prev_cores.clear();
            return Vec::new();
        }
        let count = (bytes as usize / std::mem::size_of::<CoreTimes>()).min(buf.len());
        let mut out = Vec::with_capacity(count);
        let mut prev = Vec::with_capacity(count);
        for (i, core) in buf.iter().take(count).enumerate() {
            let (idle, kernel, user) = (core.idle, core.kernel, core.user);
            let value = match self.prev_cores.get(i) {
                Some(&(prev_idle, prev_kernel, prev_user)) => {
                    let d_idle = idle.saturating_sub(prev_idle);
                    let d_kernel = kernel.saturating_sub(prev_kernel);
                    let d_user = user.saturating_sub(prev_user);
                    let total = d_kernel.saturating_add(d_user);
                    if total == 0 {
                        0.0
                    } else {
                        let busy = total.saturating_sub(d_idle);
                        ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
                    }
                }
                None => 0.0,
            };
            out.push(value);
            prev.push((idle, kernel, user));
        }
        self.prev_cores = prev;
        out
    }

    fn read_cpu(&mut self) -> Option<f32> {
        unsafe {
            let (mut idle, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
                return None;
            }
            let ticks = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
            let (idle, kernel, user) = (ticks(idle), ticks(kernel), ticks(user));
            let value = match self.prev_cpu {
                Some((prev_idle, prev_kernel, prev_user)) => {
                    let idle = idle.saturating_sub(prev_idle);
                    let kernel = kernel.saturating_sub(prev_kernel);
                    let user = user.saturating_sub(prev_user);
                    let total = kernel.saturating_add(user);
                    if total == 0 {
                        self.snapshot.cpu.unwrap_or(0.0)
                    } else {
                        let busy = total.saturating_sub(idle);
                        ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
                    }
                }
                None => 0.0,
            };
            self.prev_cpu = Some((idle, kernel, user));
            Some(value)
        }
    }
}

/// A file time as 100-nanosecond ticks.
fn filetime_ticks(time: FILETIME) -> u64 {
    ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64
}

/// Text from a fixed-size UTF-16 buffer that ends at a zero.
fn wide_text(units: &[u16]) -> String {
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end]).trim().to_string()
}

/// The name and signal of the Wi-Fi connection in use, when there is one.
fn wifi_connection() -> Option<(String, u32)> {
    unsafe {
        let mut negotiated = 0u32;
        let mut handle = HANDLE::default();
        if WlanOpenHandle(2, None, &mut negotiated, &mut handle) != 0 {
            return None;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(handle, None, &mut list) != 0 || list.is_null() {
            WlanCloseHandle(handle, None);
            return None;
        }
        let count = (*list).dwNumberOfItems as usize;
        let infos = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count);
        let mut out = None;
        for info in infos {
            if info.isState != wlan_interface_state_connected {
                continue;
            }
            let mut size = 0u32;
            let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut opcode_type = WLAN_OPCODE_VALUE_TYPE::default();
            if WlanQueryInterface(
                handle,
                &info.InterfaceGuid,
                wlan_intf_opcode_current_connection,
                None,
                &mut size,
                &mut data,
                Some(&mut opcode_type),
            ) != 0
                || data.is_null()
            {
                continue;
            }
            if (size as usize) >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                let attrs = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                let assoc = &attrs.wlanAssociationAttributes;
                let len = (assoc.dot11Ssid.uSSIDLength as usize).min(32);
                let ssid = String::from_utf8_lossy(&assoc.dot11Ssid.ucSSID[..len]).to_string();
                if !ssid.is_empty() {
                    out = Some((ssid, assoc.wlanSignalQuality.min(100)));
                }
            }
            WlanFreeMemory(data);
            if out.is_some() {
                break;
            }
        }
        WlanFreeMemory(list as *const std::ffi::c_void);
        WlanCloseHandle(handle, None);
        out
    }
}

/// The name of the Wi-Fi network in use, when there is one.
pub fn wifi_name() -> Option<String> {
    wifi_connection().map(|(name, _)| name)
}

/// The name of the wired connection in use, when there is one.
fn wired_connection() -> Option<String> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return None;
        }
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        let mut out = None;
        for row in rows {
            // IfOperStatusUp is 1; type 24 is loopback, type 71 is Wi-Fi.
            if row.OperStatus.0 != 1 || row.Type == 24 || row.Type == 71 {
                continue;
            }
            let alias = wide_text(&row.Alias);
            let name = if alias.is_empty() {
                wide_text(&row.Description)
            } else {
                alias
            };
            if !name.is_empty() {
                out = Some(name);
                break;
            }
        }
        FreeMibTable(table as *const std::ffi::c_void);
        out
    }
}

/// The connection name and the Wi-Fi signal, when there is one.
type NetInfo = (Option<String>, Option<u32>);

/// The connection name and Wi-Fi signal, looked up again every few seconds.
fn net_connection() -> NetInfo {
    static CACHE: Mutex<Option<(NetInfo, Instant)>> = Mutex::new(None);
    let Ok(mut slot) = CACHE.lock() else {
        return (None, None);
    };
    if let Some(((name, signal), at)) = slot.as_ref() {
        if at.elapsed() < Duration::from_secs(5) {
            return (name.clone(), *signal);
        }
    }
    let result = match wifi_connection() {
        Some((name, signal)) => (Some(name), Some(signal)),
        None => (wired_connection(), None),
    };
    *slot = Some((result.clone(), Instant::now()));
    result
}

/// The thermal zone temperature in degrees Celsius, looked up again every few
/// seconds. Windows reports it only on some machines.
fn temperature() -> Option<f32> {
    static CACHE: Mutex<Option<(Option<f32>, Instant)>> = Mutex::new(None);
    let Ok(mut slot) = CACHE.lock() else {
        return None;
    };
    if let Some((value, at)) = slot.as_ref() {
        if at.elapsed() < Duration::from_secs(8) {
            return *value;
        }
    }
    let value = read_temperature();
    *slot = Some((value, Instant::now()));
    value
}

/// The hottest thermal zone through WMI. The ACPI class is in tenths of a
/// Kelvin; when the machine has no ACPI zone, the thermal zone performance
/// counter is in whole Kelvin. None when the machine reports neither.
fn read_temperature() -> Option<f32> {
    wmi_temperature(
        "ROOT\\WMI",
        "SELECT CurrentTemperature FROM MSAcpi_ThermalZoneTemperature",
        "CurrentTemperature",
        |raw| raw as f32 / 10.0 - 273.15,
    )
    .or_else(|| {
        wmi_temperature(
            "ROOT\\CIMV2",
            "SELECT Temperature FROM Win32_PerfFormattedData_Counters_ThermalZoneInformation",
            "Temperature",
            // Some Windows builds give whole Kelvin, others tenths of Kelvin.
            |raw| {
                if raw > 1000 {
                    raw as f32 / 10.0 - 273.15
                } else {
                    raw as f32 - 273.15
                }
            },
        )
    })
}

/// The hottest value of one WMI temperature class, in degrees Celsius.
fn wmi_temperature(
    namespace: &str,
    wql: &str,
    field: &str,
    to_celsius: fn(i32) -> f32,
) -> Option<f32> {
    const CLSID_WBEM_LOCATOR: GUID = GUID::from_u128(0x4590f811_1d3a_11d0_891f_00aa004b2e24);
    let name = windows::core::HSTRING::from(field);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let locator: IWbemLocator =
            CoCreateInstance(&CLSID_WBEM_LOCATOR, None, CLSCTX_INPROC_SERVER).ok()?;
        let services = locator
            .ConnectServer(
                &BSTR::from(namespace),
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                0,
                &BSTR::new(),
                None::<&IWbemContext>,
            )
            .ok()?;
        let query = services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(wql),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None::<&IWbemContext>,
            )
            .ok()?;
        let mut hottest: Option<f32> = None;
        for _ in 0..8 {
            let mut objects = [None];
            let mut returned = 0u32;
            if query
                .Next(WBEM_INFINITE, &mut objects, &mut returned)
                .is_err()
                || returned == 0
            {
                break;
            }
            let Some(object) = objects[0].take() else {
                break;
            };
            let mut value = VARIANT::default();
            if object
                .Get(PCWSTR(name.as_ptr()), 0, &mut value, None, None)
                .is_err()
            {
                continue;
            }
            let Ok(raw) = i32::try_from(&value) else {
                continue;
            };
            let celsius = to_celsius(raw);
            if (-40.0..=150.0).contains(&celsius) {
                hottest = Some(hottest.map_or(celsius, |h: f32| h.max(celsius)));
            }
        }
        hottest
    }
}

fn read_memory() -> (u64, u64, u64, u64, u64) {
    unsafe {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            (
                status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
                status.ullTotalPhys,
                status.ullAvailPhys,
                status
                    .ullTotalPageFile
                    .saturating_sub(status.ullAvailPageFile),
                status.ullTotalPageFile,
            )
        } else {
            (0, 0, 0, 0, 0)
        }
    }
}

/// The times of one CPU core, as Windows stores them.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CoreTimes {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupt_count: u32,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        class: u32,
        info: *mut std::ffi::c_void,
        len: u32,
        ret: *mut u32,
    ) -> i32;
}

fn read_disk() -> (u64, u64, u64) {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let root: Vec<u16> = format!("{drive}\\").encode_utf16().chain([0]).collect();
    unsafe {
        let mut free = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        if GetDiskFreeSpaceExW(
            PCWSTR(root.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            Some(&mut total_free),
        )
        .is_ok()
        {
            (total.saturating_sub(total_free), total, total_free)
        } else {
            (0, 0, 0)
        }
    }
}

fn read_net_totals() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        let status = GetIfTable2(&mut table);
        if status.0 != 0 || table.is_null() {
            return None;
        }
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        let (mut rx, mut tx) = (0u64, 0u64);
        for row in rows {
            // IfOperStatusUp is 1; type 24 is the software loopback.
            if row.OperStatus.0 != 1 || row.Type == 24 {
                continue;
            }
            rx = rx.saturating_add(row.InOctets);
            tx = tx.saturating_add(row.OutOctets);
        }
        FreeMibTable(table as *const std::ffi::c_void);
        Some((rx, tx))
    }
}

fn read_battery() -> Option<Battery> {
    unsafe {
        let mut status = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut status).is_err() {
            return None;
        }
        // 128 = no system battery, 255 = unknown.
        if status.BatteryFlag == 255 || status.BatteryFlag & 128 != 0 {
            return None;
        }
        let charging = status.BatteryFlag & 8 != 0;
        let percent = (status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent);
        let seconds_left =
            (status.BatteryLifeTime != u32::MAX && status.BatteryLifeTime > 0 && !charging)
                .then_some(status.BatteryLifeTime);
        Some(Battery {
            percent,
            charging,
            on_ac: status.ACLineStatus == 1,
            seconds_left,
        })
    }
}

/// True when Windows reports a battery, as on a laptop.
pub fn battery_present() -> bool {
    read_battery().is_some()
}

/// True when at least one turned-on part has something to show. A monitor
/// with only the battery on a machine without one has nothing to show.
pub fn has_content(parts: Parts) -> bool {
    !active_kinds(parts, battery_present()).is_empty()
}

// In this version of the windows crate the PDH handles are plain `isize`
// values, not named types.
type PdhQuery = isize;
type PdhCounter = isize;

/// The GPU counters, kept open for the whole run.
struct GpuCounters {
    query: PdhQuery,
    engine: Option<PdhCounter>,
    memory: Option<PdhCounter>,
}

// The handles are only used while the collector mutex is held.
unsafe impl Send for GpuCounters {}

impl GpuCounters {
    fn new() -> Option<Self> {
        unsafe {
            let mut query: PdhQuery = 0;
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut engine: PdhCounter = 0;
            let engine_ok = PdhAddEnglishCounterW(
                query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut engine,
            ) == 0;
            if !engine_ok {
                let _ = PdhCloseQuery(query);
                return None;
            }
            let mut memory: PdhCounter = 0;
            let memory_ok = PdhAddEnglishCounterW(
                query,
                w!("\\GPU Adapter Memory(*)\\Dedicated Usage"),
                0,
                &mut memory,
            ) == 0;
            // Prime the rate counters: the first read then gives a value.
            let _ = PdhCollectQueryData(query);
            Some(GpuCounters {
                query,
                engine: Some(engine),
                memory: memory_ok.then_some(memory),
            })
        }
    }

    fn read(&self) -> (Option<f32>, Option<u64>) {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return (None, None);
            }
            let mut engines: HashMap<String, f64> = HashMap::new();
            if let Some(counter) = self.engine {
                for (name, value) in read_counter(counter) {
                    if let Some(key) = engine_key(&name) {
                        *engines.entry(key.to_string()).or_default() += value;
                    }
                }
            }
            let usage = if engines.is_empty() {
                None
            } else {
                Some(
                    engines
                        .values()
                        .copied()
                        .fold(0.0, f64::max)
                        .clamp(0.0, 100.0) as f32,
                )
            };
            let memory = self.memory.map(|counter| {
                read_counter(counter)
                    .into_iter()
                    .map(|(_, value)| value.max(0.0) as u64)
                    .sum()
            });
            (usage, memory)
        }
    }
}

impl Drop for GpuCounters {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

/// One instance name gives its engine: `pid_1234_luid_..._eng_0_engtype_3d`
/// becomes `luid_..._eng_0`, so processes on the same engine add up.
fn engine_key(instance: &str) -> Option<&str> {
    let start = instance.find("luid_")?;
    let end = instance.find("_engtype_").unwrap_or(instance.len());
    instance.get(start..end)
}

unsafe fn read_counter(counter: PdhCounter) -> Vec<(String, f64)> {
    loop {
        let mut size = 0u32;
        let mut count = 0u32;
        let status =
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
        if status != PDH_MORE_DATA {
            return Vec::new();
        }
        let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if size == 0 {
            return Vec::new();
        }
        let slots = (size as usize).div_ceil(item_size);
        let mut buffer = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); slots];
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            Some(buffer.as_mut_ptr()),
        );
        if status == PDH_MORE_DATA {
            continue;
        }
        if status != 0 {
            return Vec::new();
        }
        let mut values = Vec::new();
        for item in buffer.iter().take(count as usize) {
            let cstatus = item.FmtValue.CStatus;
            if cstatus != PDH_CSTATUS_VALID_DATA && cstatus != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            let Ok(name) = item.szName.to_string() else {
                continue;
            };
            values.push((name.to_lowercase(), item.FmtValue.Anonymous.doubleValue));
        }
        return values;
    }
}

/// One part of the monitor, in the order it shows on the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartKind {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Battery,
}

/// How the monitor fits the bar it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMode {
    /// a thin horizontal bar: one line per part, with separators
    Compact,
    /// a normal horizontal bar: a bold value above each label
    Stacked,
    /// a thick horizontal bar: a small graph above the values
    Graph,
    /// a vertical bar: one block per part down the bar
    Vertical,
}

/// Pick the bar layout from its direction and the room inside the bar.
pub fn bar_mode(vertical: bool, content_height: f32) -> BarMode {
    if vertical {
        BarMode::Vertical
    } else if content_height >= 60.0 {
        BarMode::Graph
    } else if content_height >= 36.0 {
        BarMode::Stacked
    } else {
        BarMode::Compact
    }
}

/// One cell of the monitor on the bar. The geometry is in logical pixels
/// inside the module.
pub struct BarCell {
    pub kind: PartKind,
    pub label: String,
    pub value: String,
    /// The second value line of the network part (upload).
    pub value2: String,
    /// True when the cell shows two value lines.
    pub two: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn active_kinds(parts: Parts, battery_on: bool) -> Vec<PartKind> {
    let mut kinds = Vec::new();
    if parts.cpu {
        kinds.push(PartKind::Cpu);
    }
    if parts.memory {
        kinds.push(PartKind::Memory);
    }
    if parts.disk {
        kinds.push(PartKind::Disk);
    }
    if parts.network {
        kinds.push(PartKind::Network);
    }
    if parts.gpu {
        kinds.push(PartKind::Gpu);
    }
    if parts.battery && battery_on {
        kinds.push(PartKind::Battery);
    }
    kinds
}

fn cell_width(kind: PartKind, mode: BarMode) -> f32 {
    match mode {
        BarMode::Compact => match kind {
            PartKind::Cpu => 60.0,
            PartKind::Memory => 60.0,
            PartKind::Disk => 64.0,
            PartKind::Network => 122.0,
            PartKind::Gpu => 60.0,
            PartKind::Battery => 68.0,
        },
        BarMode::Stacked => match kind {
            PartKind::Cpu => 46.0,
            PartKind::Memory => 46.0,
            PartKind::Disk => 50.0,
            PartKind::Network => 70.0,
            PartKind::Gpu => 46.0,
            PartKind::Battery => 52.0,
        },
        BarMode::Graph => match kind {
            PartKind::Cpu => 52.0,
            PartKind::Memory => 52.0,
            PartKind::Disk => 54.0,
            PartKind::Network => 88.0,
            PartKind::Gpu => 52.0,
            PartKind::Battery => 56.0,
        },
        BarMode::Vertical => 0.0,
    }
}

fn cell_height(kind: PartKind) -> f32 {
    if kind == PartKind::Network {
        40.0
    } else {
        28.0
    }
}

fn percent_text(used: Option<f32>) -> String {
    used.map(|v| format!("{}%", v.round().clamp(0.0, 100.0) as i32))
        .unwrap_or_else(|| "--".to_string())
}

/// The cells of the monitor, with the parts that are turned on.
pub fn bar_cells(parts: Parts, snapshot: &Snapshot, mode: BarMode) -> Vec<BarCell> {
    let kinds = active_kinds(parts, snapshot.battery.is_some());
    let mut cells: Vec<BarCell> = Vec::new();
    for kind in kinds {
        let (label, value, value2, two) = match kind {
            PartKind::Cpu => ("CPU", percent_text(snapshot.cpu), String::new(), false),
            PartKind::Memory => (
                "MEM",
                if snapshot.mem_total > 0 {
                    format!("{}%", percent(snapshot.mem_used, snapshot.mem_total))
                } else {
                    "--".to_string()
                },
                String::new(),
                false,
            ),
            PartKind::Disk => (
                "DISK",
                if snapshot.disk_total > 0 {
                    format!("{}%", percent(snapshot.disk_used, snapshot.disk_total))
                } else {
                    "--".to_string()
                },
                String::new(),
                false,
            ),
            PartKind::Network => {
                let down = format!("↓{}", compact_speed(snapshot.net_down));
                let up = format!("↑{}", compact_speed(snapshot.net_up));
                if mode == BarMode::Compact {
                    ("NET", format!("{down} {up}"), String::new(), false)
                } else {
                    ("NET", down, up, true)
                }
            }
            PartKind::Gpu => ("GPU", percent_text(snapshot.gpu), String::new(), false),
            PartKind::Battery => {
                let value = match snapshot.battery.as_ref() {
                    Some(battery) => {
                        let mut v = battery
                            .percent
                            .map(|p| format!("{p}%"))
                            .unwrap_or_else(|| "--".to_string());
                        if battery.charging {
                            v.push('+');
                        }
                        v
                    }
                    None => "--".to_string(),
                };
                ("BAT", value, String::new(), false)
            }
        };
        cells.push(BarCell {
            kind,
            label: label.to_string(),
            value,
            value2,
            two,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
    }
    match mode {
        BarMode::Vertical => {
            let mut y = 4.0;
            for cell in &mut cells {
                cell.x = 0.0;
                cell.y = y;
                cell.width = 0.0;
                cell.height = cell_height(cell.kind);
                y += cell.height + 4.0;
            }
        }
        _ => {
            let mut x = 4.0;
            for cell in &mut cells {
                cell.x = x;
                cell.y = 0.0;
                cell.width = cell_width(cell.kind, mode);
                cell.height = 0.0;
                x += cell.width + 10.0;
            }
        }
    }
    cells
}

fn extent(kinds: &[PartKind], mode: BarMode) -> f32 {
    if kinds.is_empty() {
        return if mode == BarMode::Vertical {
            40.0
        } else {
            86.0
        };
    }
    let gaps = 4.0 * (kinds.len() as f32 - 1.0);
    match mode {
        BarMode::Vertical => 8.0 + kinds.iter().map(|k| cell_height(*k)).sum::<f32>() + gaps,
        _ => {
            8.0 + kinds.iter().map(|k| cell_width(*k, mode)).sum::<f32>()
                + 10.0 * (kinds.len() as f32 - 1.0)
        }
    }
}

/// The logical pixels the module needs along its main axis, scaled to device
/// pixels.
pub fn preferred_size(parts: Parts, mode: BarMode, dpi: i32) -> i32 {
    let kinds = active_kinds(parts, battery_present());
    let logical = extent(&kinds, mode);
    let device = (logical * dpi as f32 / 96.0).round() as i32;
    device.max(if mode == BarMode::Vertical { 24 } else { 40 })
}

/// The rows of the detail panel: one label and one value each.
pub fn detail_rows(parts: Parts, snapshot: &Snapshot) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut push = |label: &str, value: String| rows.push((label.to_string(), value));
    if parts.cpu {
        push(
            "CPU use",
            snapshot
                .cpu
                .map(|v| format!("{}%", v.round().clamp(0.0, 100.0) as i32))
                .unwrap_or_else(|| "Not available".to_string()),
        );
        if let Some(temp) = snapshot.temp {
            push("Temperature", format!("{:.0} °C", temp));
        }
    }
    if parts.memory {
        if snapshot.mem_total > 0 {
            push(
                "Memory use",
                format!("{}%", percent(snapshot.mem_used, snapshot.mem_total)),
            );
            push(
                "Memory",
                format!(
                    "{} / {}",
                    format_size(snapshot.mem_used),
                    format_size(snapshot.mem_total)
                ),
            );
            push("Available", format_size(snapshot.mem_avail));
            if snapshot.page_total > 0 {
                push(
                    "Page file",
                    format!(
                        "{} / {}",
                        format_size(snapshot.page_used),
                        format_size(snapshot.page_total)
                    ),
                );
            }
        } else {
            push("Memory", "Not available".to_string());
        }
    }
    if parts.disk {
        if snapshot.disk_total > 0 {
            push(
                "Disk use",
                format!("{}%", percent(snapshot.disk_used, snapshot.disk_total)),
            );
            push(
                "Disk free",
                format!(
                    "{} of {}",
                    format_size(snapshot.disk_free),
                    format_size(snapshot.disk_total)
                ),
            );
        } else {
            push("Disk", "Not available".to_string());
        }
    }
    if parts.network {
        if let Some(name) = &snapshot.net_name {
            push("Connection", name.clone());
        }
        if let Some(signal) = snapshot.net_signal {
            push("Signal", format!("{signal}%"));
        }
        push("Download", format_speed(snapshot.net_down));
        push("Upload", format_speed(snapshot.net_up));
        push("Downloaded", format_size(snapshot.net_rx_total));
        push("Uploaded", format_size(snapshot.net_tx_total));
    }
    if parts.gpu {
        push(
            "GPU use",
            snapshot
                .gpu
                .map(|v| format!("{}%", v.round().clamp(0.0, 100.0) as i32))
                .unwrap_or_else(|| "Not available".to_string()),
        );
        push(
            "GPU memory",
            snapshot
                .gpu_memory
                .map(format_size)
                .unwrap_or_else(|| "Not available".to_string()),
        );
    }
    if parts.battery {
        if let Some(battery) = &snapshot.battery {
            push(
                "Battery",
                battery
                    .percent
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "Unknown".to_string()),
            );
            let power = if battery.charging {
                "Charging".to_string()
            } else if battery.on_ac {
                "On AC power".to_string()
            } else if let Some(seconds) = battery.seconds_left {
                format!("On battery, {} left", format_time(seconds))
            } else {
                "On battery".to_string()
            };
            push("Power", power);
        } else {
            push("Battery", "Not found".to_string());
        }
    }
    drop(push);
    if rows.is_empty() {
        rows.push(("Monitor".to_string(), "No items turned on".to_string()));
    }
    rows
}

/// One cell for each CPU core: its number and its use.
pub fn detail_cores(parts: Parts, snapshot: &Snapshot) -> Vec<(String, String)> {
    if !parts.cpu || snapshot.cores.is_empty() {
        return Vec::new();
    }
    snapshot
        .cores
        .iter()
        .enumerate()
        .map(|(i, value)| {
            (
                format!("Core {}", i + 1),
                format!("{}%", value.round().clamp(0.0, 100.0) as i32),
            )
        })
        .collect()
}

fn percent(used: u64, total: u64) -> i32 {
    if total == 0 {
        return 0;
    }
    ((used as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as i32
}

/// A size in bytes for the detail panel: GB, MB or KB.
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else if bytes >= MB {
        format!("{:.0} MB", bytes / MB)
    } else {
        format!("{:.0} KB", bytes / KB)
    }
}

/// A speed in bytes per second for the detail panel.
pub fn format_speed(bytes_per_second: f64) -> String {
    let value = bytes_per_second.max(0.0);
    if value >= 1_000_000.0 {
        format!("{:.1} MB/s", value / 1_000_000.0)
    } else if value >= 1_000.0 {
        format!("{:.1} KB/s", value / 1_000.0)
    } else {
        format!("{value:.0} B/s")
    }
}

/// A short speed for the bar, such as `1.2M` or `80K`.
pub fn compact_speed(bytes_per_second: f64) -> String {
    let value = bytes_per_second.max(0.0);
    if value >= 1_000_000.0 {
        let v = value / 1_000_000.0;
        if v >= 100.0 {
            format!("{v:.0}M")
        } else {
            format!("{v:.1}M")
        }
    } else if value >= 1_000.0 {
        let v = value / 1_000.0;
        if v >= 100.0 {
            format!("{v:.0}K")
        } else {
            format!("{v:.1}K")
        }
    } else {
        format!("{value:.0}B")
    }
}

fn format_time(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            cpu: Some(12.4),
            cores: vec![10.0, 20.0],
            mem_used: 8 * 1024 * 1024 * 1024,
            mem_total: 16 * 1024 * 1024 * 1024,
            mem_avail: 8 * 1024 * 1024 * 1024,
            page_used: 3 * 1024 * 1024 * 1024,
            page_total: 12 * 1024 * 1024 * 1024,
            disk_used: 250_000_000_000,
            disk_total: 500_000_000_000,
            disk_free: 250_000_000_000,
            net_down: 1_250_000.0,
            net_up: 80_000.0,
            net_rx_total: 4 * 1024 * 1024 * 1024,
            net_tx_total: 512 * 1024 * 1024,
            gpu: Some(33.0),
            gpu_memory: Some(2 * 1024 * 1024 * 1024),
            battery: Some(Battery {
                percent: Some(80),
                charging: true,
                on_ac: true,
                seconds_left: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn bar_cells_show_only_the_parts_that_are_on() {
        let snap = snapshot();
        let cells = bar_cells(Parts::default(), &snap, BarMode::Stacked);
        let labels: Vec<&str> = cells.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["CPU", "MEM", "BAT"]);
        assert_eq!(cells[0].value, "12%");
        assert_eq!(cells[1].value, "50%");
        assert_eq!(cells[2].value, "80%+");
        let parts = Parts {
            cpu: false,
            memory: false,
            disk: true,
            network: true,
            gpu: true,
            battery: false,
            ..Parts::default()
        };
        let cells = bar_cells(parts.clone(), &snap, BarMode::Stacked);
        let net = cells
            .iter()
            .find(|c| c.kind == PartKind::Network)
            .expect("no network cell");
        assert!(net.two);
        assert_eq!(net.value, "↓1.2M");
        assert_eq!(net.value2, "↑80.0K");
        let compact = bar_cells(parts.clone(), &snap, BarMode::Compact);
        let net = compact
            .iter()
            .find(|c| c.kind == PartKind::Network)
            .expect("no network cell");
        assert!(!net.two);
        assert_eq!(net.value, "↓1.2M ↑80.0K");
    }

    #[test]
    fn battery_is_left_out_when_there_is_none() {
        let mut snap = snapshot();
        snap.battery = None;
        let cells = bar_cells(Parts::default(), &snap, BarMode::Stacked);
        assert_eq!(
            cells.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
            ["CPU", "MEM"]
        );
        let parts = Parts {
            battery: true,
            ..Parts::default()
        };
        assert!(detail_rows(parts, &snap)
            .iter()
            .any(|(label, value)| label == "Battery" && value == "Not found"));
    }

    #[test]
    fn cells_sit_beside_each_other_without_overlap() {
        let snap = snapshot();
        let parts = Parts {
            cpu: true,
            memory: true,
            disk: true,
            network: true,
            gpu: true,
            battery: true,
            ..Parts::default()
        };
        let cells = bar_cells(parts.clone(), &snap, BarMode::Stacked);
        for pair in cells.windows(2) {
            assert!(
                pair[0].x + pair[0].width + 10.0 <= pair[1].x + 0.01,
                "cells overlap"
            );
        }
        // The network cell has a second line, so it sits above the label.
        let vertical = bar_cells(parts.clone(), &snap, BarMode::Vertical);
        for pair in vertical.windows(2) {
            assert!(pair[0].y + pair[0].height < pair[1].y);
        }
        assert!(vertical
            .iter()
            .any(|c| c.kind == PartKind::Network && c.two));
    }

    #[test]
    fn the_bar_mode_follows_the_room_in_the_bar() {
        assert_eq!(bar_mode(false, 24.0), BarMode::Compact);
        assert_eq!(bar_mode(false, 40.0), BarMode::Stacked);
        assert_eq!(bar_mode(false, 70.0), BarMode::Graph);
        assert_eq!(bar_mode(true, 70.0), BarMode::Vertical);
    }

    #[test]
    fn detail_rows_cover_each_part() {
        let snap = snapshot();
        let parts = Parts {
            cpu: true,
            memory: true,
            disk: true,
            network: true,
            gpu: true,
            battery: true,
            ..Parts::default()
        };
        let rows = detail_rows(parts.clone(), &snap);
        assert!(rows.contains(&("CPU use".to_string(), "12%".to_string())));
        assert!(rows.contains(&("Memory".to_string(), "8.0 GB / 16.0 GB".to_string())));
        assert!(rows.contains(&("Available".to_string(), "8.0 GB".to_string())));
        assert!(rows.contains(&("Page file".to_string(), "3.0 GB / 12.0 GB".to_string())));
        assert!(rows.contains(&("Download".to_string(), "1.2 MB/s".to_string())));
        assert!(rows.contains(&("Upload".to_string(), "80.0 KB/s".to_string())));
        assert!(rows.contains(&("Downloaded".to_string(), "4.0 GB".to_string())));
        assert!(rows.contains(&("Uploaded".to_string(), "512 MB".to_string())));
        let cores = detail_cores(parts.clone(), &snap);
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[0], ("Core 1".to_string(), "10%".to_string()));
        assert_eq!(cores[1], ("Core 2".to_string(), "20%".to_string()));
        assert!(rows.contains(&("GPU memory".to_string(), "2.0 GB".to_string())));
        assert!(rows.contains(&("Power".to_string(), "Charging".to_string())));
    }

    #[test]
    fn gpu_engines_add_up_per_engine() {
        assert_eq!(
            engine_key("pid_1234_luid_0x00000000_0x0000d1b2_phys_0_eng_0_engtype_3d"),
            Some("luid_0x00000000_0x0000d1b2_phys_0_eng_0")
        );
        assert_eq!(engine_key("invalid"), None);
    }

    #[test]
    fn sizes_and_speeds_are_readable() {
        assert_eq!(format_size(2 * 1024 * 1024 * 1024), "2.0 GB");
        assert_eq!(format_speed(1_250_000.0), "1.2 MB/s");
        assert_eq!(compact_speed(1_250_000.0), "1.2M");
        assert_eq!(compact_speed(80_000.0), "80.0K");
    }
}
