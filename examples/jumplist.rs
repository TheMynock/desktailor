//! Probe: what does Windows give us for one app's jump list?
//!
//! Run:
//!   cargo run --example jumplist -- --store "C:\Windows\explorer.exe"
//!   cargo run --example jumplist -- --store Brave
//!   cargo run --example jumplist -- --api "C:\Windows\explorer.exe"
//!   cargo run --example jumplist -- --hash Brave
//!   cargo run --example jumplist -- --crc
//!
//! `--store` reads the jump list file the shell keeps for an app
//! (`%APPDATA%\Microsoft\Windows\Recent\AutomaticDestinations`) and prints the
//! shortcuts inside it. `--api` tries the documented read call instead, which
//! gave nothing on Windows 11.

use windows::core::{Interface, GUID, HSTRING, PWSTR};
use windows::Win32::System::Com::StructuredStorage::{IStorage, StgOpenStorage};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IBindCtx, IPersistStream, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STATSTG, STGM_READ, STGM_SHARE_DENY_WRITE, STGM_SHARE_EXCLUSIVE,
};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IApplicationDocumentLists, IEnumObjects, IShellItem, IShellItem2, IShellLinkW,
    SHCreateItemFromParsingName, SetCurrentProcessExplicitAppUserModelID, ShellLink, ADLT_FREQUENT,
    ADLT_RECENT, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
};

/// PKEY_Title: {F29F85E0-4FF9-1068-AB91-08002B27B3D9}, 2.
const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};

/// The stored title of a shortcut, read from its property store. Windows keeps
/// the task names there, not in the shortcut's comment field.
fn stored_title(chunk: &[u8]) -> String {
    let temp = std::env::temp_dir().join(format!("jl-probe-{}.lnk", std::process::id()));
    if std::fs::write(&temp, chunk).is_err() {
        return String::new();
    }
    let text = shell_item(&temp.to_string_lossy())
        .ok()
        .and_then(|item| item.cast::<IShellItem2>().ok())
        .and_then(|item| unsafe { item.GetString(&PKEY_TITLE) }.ok())
        .map(pstr)
        .unwrap_or_default();
    let _ = std::fs::remove_file(&temp);
    text
}

/// PKEY_AppUserModel_ID: {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5.
const PKEY_APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// The shell's own CRC-64 polynomial, used for jump list file names.
const APPID_POLY: u64 = 0x92C6_4265_D321_39A4;

// ------------------------------------------------------------- crc -------

fn crc64_reflected(data: &[u8], poly: u64, init: u64, xorout: u64) -> u64 {
    let mut crc = init;
    for b in data {
        crc ^= *b as u64;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ poly
            } else {
                crc >> 1
            };
        }
    }
    crc ^ xorout
}

fn crc64_msb(data: &[u8], poly: u64, init: u64, xorout: u64) -> u64 {
    let mut crc = init;
    for b in data {
        crc ^= (*b as u64) << 56;
        for _ in 0..8 {
            crc = if crc & (1 << 63) != 0 {
                (crc << 1) ^ poly
            } else {
                crc << 1
            };
        }
    }
    crc ^ xorout
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// App ID the shell uses in a jump list file name: uppercase UTF-16, CRC-64,
/// started at all ones, no final inversion.
fn app_hash(id: &str) -> String {
    format!(
        "{:016x}",
        crc64_reflected(&utf16(&id.to_uppercase()), APPID_POLY, u64::MAX, 0)
    )
}

/// Strings the shell might hash for a program: the path itself, the path with
/// a known folder replaced by its GUID, and the system-folder forms.
fn candidates(path: &str) -> Vec<String> {
    let mut out = vec![path.to_string()];
    let dirs = [
        ("WINDIR", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
        ("SystemRoot", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
        ("ProgramFiles", "{905E63B6-C1BF-494E-B29C-65B732D3D21A}"),
        (
            "ProgramFiles(x86)",
            "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}",
        ),
        ("ProgramW6432", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        ("LOCALAPPDATA", "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}"),
        ("APPDATA", "{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}"),
        ("USERPROFILE", "{5E6C858F-0E22-4760-9AFE-EA3317B67173}"),
    ];
    let lower_path = path.to_lowercase();
    for (env, guid) in dirs {
        if let Ok(dir) = std::env::var(env) {
            let lower = dir.trim_end_matches('\\').to_lowercase();
            if lower.is_empty() {
                continue;
            }
            if let Some(rest) = lower_path.strip_prefix(&lower) {
                out.push(format!("{guid}{rest}"));
            }
        }
    }
    // The system folders have their own GUIDs.
    if let Ok(win) = std::env::var("WINDIR") {
        let win = win.trim_end_matches('\\').to_lowercase();
        for (dir, guid) in [
            (
                format!("{win}\\system32"),
                "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}",
            ),
            (
                format!("{win}\\syswow64"),
                "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}",
            ),
        ] {
            if let Some(rest) = lower_path.strip_prefix(&dir) {
                out.push(format!("{guid}{rest}"));
            }
        }
    }
    out
}

fn jump_list_file(text: &str) -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_default();
    std::path::PathBuf::from(base)
        .join(r"Microsoft\Windows\Recent\AutomaticDestinations")
        .join(format!("{}.automaticDestinations-ms", app_hash(text)))
}

fn wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn err(e: windows::core::Error) -> String {
    format!("{e} (0x{:08X})", e.code().0 as u32)
}

// --------------------------------------------------------- the store -------

/// Open the app's jump list file and print every shortcut in it.
fn read_store(arg: &str) {
    println!("== jump list store for {arg}");
    let mut file = std::path::PathBuf::new();
    for cand in candidates(arg) {
        let f = jump_list_file(&cand);
        if f.exists() {
            println!("  app id {:<16}  {cand}", app_hash(&cand));
            file = f;
            break;
        }
    }
    if file.as_os_str().is_empty() {
        println!("  no file for any candidate");
        return;
    }
    println!("  file {}", file.display());

    let storage: IStorage = match unsafe {
        StgOpenStorage(
            &HSTRING::from(file.to_string_lossy().as_ref()),
            None::<&IStorage>,
            STGM_READ | STGM_SHARE_DENY_WRITE,
            None,
            0,
        )
    } {
        Ok(s) => s,
        Err(e) => {
            println!("  StgOpenStorage -> {}", err(e));
            return;
        }
    };

    let mut names: Vec<String> = Vec::new();
    let iter = match unsafe { storage.EnumElements(0, None, 0) } {
        Ok(i) => i,
        Err(e) => {
            println!("  EnumElements -> {}", err(e));
            return;
        }
    };
    loop {
        let mut stat = [STATSTG::default()];
        if unsafe { iter.Next(&mut stat, None) }.is_err() || stat[0].pwcsName.is_null() {
            break;
        }
        let name = unsafe { stat[0].pwcsName.to_string() }.unwrap_or_default();
        unsafe {
            let _ =
                windows::Win32::System::Com::CoTaskMemFree(Some(stat[0].pwcsName.0 as *const _));
        }
        if stat[0].r#type == 2 {
            names.push(name);
        }
    }
    println!("  streams: {}", names.len());

    let mut shown = 0;
    for name in &names {
        if name == "DestList" {
            continue;
        }
        let stream = match unsafe {
            storage.OpenStream(
                &HSTRING::from(name.as_str()),
                None,
                STGM_READ | STGM_SHARE_EXCLUSIVE,
                0,
            )
        } {
            Ok(s) => s,
            Err(_) => continue,
        };
        let link: IShellLinkW =
            match unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) } {
                Ok(l) => l,
                Err(e) => {
                    println!("  ShellLink -> {}", err(e));
                    return;
                }
            };
        let Ok(persist) = link.cast::<IPersistStream>() else {
            println!("  no IPersistStream");
            return;
        };
        if unsafe { persist.Load(&stream) }.is_err() {
            println!("  stream {name}: Load failed");
            continue;
        }
        let mut path = [0u16; 1024];
        let mut desc = [0u16; 512];
        let named = unsafe { link.GetDescription(&mut desc) }.is_ok();
        let pathed = unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.is_ok();
        shown += 1;
        let path_text = if pathed { wide(&path) } else { String::new() };
        println!(
            "    {shown}. \"{}\"  {}",
            if named { wide(&desc) } else { String::new() },
            if path_text.is_empty() {
                "(no file path)".to_string()
            } else {
                path_text
            }
        );
    }
    if shown == 0 {
        println!("  no shortcuts inside");
    }
}

// ---------------------------------------------------- shortcuts -------

fn walk_lnks(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_lnks(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

/// Target program and app id of one Start Menu shortcut.
fn shortcut_ids(lnk: &std::path::Path) -> Option<(std::path::PathBuf, String)> {
    use windows::Win32::System::Com::IPersistFile;
    let item = shell_item(&lnk.to_string_lossy()).ok()?;
    let aumid = aumid_of(&item)?;
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let persist: IPersistFile = link.cast().ok()?;
    unsafe { persist.Load(&HSTRING::from(lnk.to_string_lossy().as_ref()), STGM_READ) }.ok()?;
    let mut buf = [0u16; 1024];
    unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0) }.ok()?;
    let path = std::path::PathBuf::from(wide(&buf));
    (!path.as_os_str().is_empty()).then_some((path, aumid))
}

/// Build the exe -> app id map from the Start Menu shortcuts.
fn list_links() {
    let mut links: Vec<std::path::PathBuf> = Vec::new();
    for dir in [
        std::env::var("APPDATA")
            .ok()
            .map(|d| std::path::PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")),
        std::env::var("ProgramData")
            .ok()
            .map(|d| std::path::PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")),
    ]
    .into_iter()
    .flatten()
    {
        walk_lnks(&dir, &mut links);
    }
    println!("shortcuts: {}", links.len());
    let mut with_id = 0;
    let mut with_file = 0;
    for lnk in &links {
        if let Some((exe, aumid)) = shortcut_ids(lnk) {
            with_id += 1;
            let file = jump_list_file(&aumid);
            if file.exists() {
                with_file += 1;
                println!("  {}  ->  {aumid}", exe.display());
            }
        }
    }
    println!("shortcuts with an app id: {with_id}, with a jump list file: {with_file}");
}

// --------------------------------------------------- custom file -------

/// A Windows shortcut starts with this: header size (0x4C) and the class id.
const LNK_START: [u8; 20] = [
    0x4c, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x46,
];

/// Read one custom destinations file: the app's own tasks.
fn read_custom(path: &str) {
    println!("== custom destinations {path}");
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            println!("  read -> {e}");
            return;
        }
    };
    println!(
        "  version {}  categories {}  size {}",
        u32::from_le_bytes(data[0..4].try_into().unwrap()),
        u32::from_le_bytes(data[4..8].try_into().unwrap()),
        data.len()
    );

    let mut starts: Vec<usize> = Vec::new();
    let mut i = 0;
    while i + LNK_START.len() <= data.len() {
        if data[i..i + LNK_START.len()] == LNK_START {
            starts.push(i);
            i += LNK_START.len();
        } else {
            i += 1;
        }
    }
    println!("  shortcut headers: {}", starts.len());

    let mut shown = 0;
    for (n, start) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(data.len());
        let chunk = &data[*start..end];
        let Some(stream) = (unsafe { windows::Win32::UI::Shell::SHCreateMemStream(Some(chunk)) })
        else {
            continue;
        };
        let Ok(link) = (unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) })
            as Result<IShellLinkW, _>
        else {
            break;
        };
        let Ok(persist) = link.cast::<IPersistStream>() else {
            break;
        };
        if unsafe { persist.Load(&stream) }.is_err() {
            continue;
        }
        let mut path = [0u16; 1024];
        let mut desc = [0u16; 512];
        let mut args = [0u16; 512];
        let titled = unsafe { link.GetDescription(&mut desc) }.is_ok();
        let pathed = unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.is_ok();
        let arged = unsafe { link.GetArguments(&mut args) }.is_ok();
        shown += 1;
        println!("    stored title \"{}\"", stored_title(chunk));
        println!(
            "    {shown}. \"{}\"  {} {}",
            if titled { wide(&desc) } else { String::new() },
            if pathed { wide(&path) } else { String::new() },
            if arged { wide(&args) } else { String::new() }
        );
    }
    if shown == 0 {
        println!("  no tasks read");
    }
}

// -------------------------------------------------------- windows -------

/// The AppUserModelID on a window, the value the shell hashes for packaged
/// apps.
fn window_aumid(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_APP_ID) }.ok()?;
    let raw: PWSTR =
        unsafe { windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&value) }
            .ok()?;
    if raw.is_null() {
        return None;
    }
    let text = unsafe { raw.to_string() }.unwrap_or_default();
    unsafe {
        let _ = windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as *const _));
    }
    (!text.is_empty()).then_some(text)
}

fn exe_of(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let mut pid = 0u32;
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = windows::Win32::Foundation::CloseHandle(process);
        if ok.is_err() || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(
            &buf[..(len as usize).min(buf.len())],
        ))
    }
}

unsafe extern "system" fn collect(
    hwnd: windows::Win32::Foundation::HWND,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::BOOL {
    let list = &mut *(lparam.0 as *mut Vec<isize>);
    list.push(hwnd.0 as isize);
    windows::Win32::Foundation::TRUE
}

/// Look at open windows: which app id do they carry, and is there a jump list
/// for it? This is the same lookup the panel does.
fn look_at_windows(filter: &str) {
    let filter = filter.to_lowercase();
    let mut list: Vec<isize> = Vec::new();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(collect),
            windows::Win32::Foundation::LPARAM(&mut list as *mut Vec<isize> as isize),
        );
    }
    let mut seen = 0;
    for h in list {
        let hwnd = windows::Win32::Foundation::HWND(h as *mut std::ffi::c_void);
        let visible = unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) };
        if !visible.as_bool() {
            continue;
        }
        let exe = exe_of(hwnd).unwrap_or_default();
        if !filter.is_empty() && !exe.to_lowercase().contains(&filter) {
            continue;
        }
        let aumid = window_aumid(hwnd);
        let file = aumid.as_deref().map(jump_list_file);
        println!(
            "  hwnd {h}  {}  aumid {}  file {}  exe {}",
            unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW(hwnd) },
            aumid.as_deref().unwrap_or("- none -"),
            match file {
                Some(f) if f.exists() => "yes",
                Some(_) => "no",
                None => "-",
            },
            exe.rsplit('\\').next().unwrap_or(&exe)
        );
        seen += 1;
        if seen >= 12 {
            break;
        }
    }
    if seen == 0 {
        println!("  no window with an app id");
    }
}

// ------------------------------------------------------------- api -------

fn pstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe {
        let _ = windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
    }
    s
}

fn aumid_of(item: &IShellItem) -> Option<String> {
    let item2: IShellItem2 = item.cast().ok()?;
    let raw = unsafe { item2.GetString(&PKEY_APP_ID) }.ok()?;
    let s = pstr(raw);
    (!s.is_empty()).then_some(s)
}

fn shell_item(path: &str) -> windows::core::Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None::<&IBindCtx>) }
}

fn display(item: &IShellItem) -> String {
    let name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }
        .map(pstr)
        .unwrap_or_default();
    let path = unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) }
        .map(pstr)
        .unwrap_or_default();
    format!("{name}  [{path}]")
}

fn dump_list(
    item: &IShellItem,
    label: &str,
    kind: windows::Win32::UI::Shell::APPDOCLISTTYPE,
    aumid: Option<&str>,
) {
    let lists: IApplicationDocumentLists =
        match unsafe { item.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems) } {
            Ok(l) => l,
            Err(e) => {
                println!("  {label}: BindToHandler(BHID_EnumItems) -> {}", err(e));
                return;
            }
        };
    println!("  {label}: got IApplicationDocumentLists");
    if let Some(id) = aumid {
        match unsafe { lists.SetAppID(&HSTRING::from(id)) } {
            Ok(()) => println!("  {label}: SetAppID ok"),
            Err(e) => println!("  {label}: SetAppID -> {}", err(e)),
        }
    }
    let list: IEnumObjects = match unsafe { lists.GetList(kind, 8) } {
        Ok(l) => l,
        Err(e) => {
            println!("  {label}: GetList -> {}", err(e));
            return;
        }
    };
    let mut count = 0;
    loop {
        let mut one: [*mut std::ffi::c_void; 1] = [std::ptr::null_mut()];
        let more = unsafe { list.Next(&IShellItem::IID, &mut one, None) }.is_ok();
        if !more || one[0].is_null() {
            break;
        }
        let entry = unsafe { IShellItem::from_raw(one[0]) };
        count += 1;
        println!("    {count}. {}", display(&entry));
    }
    if count == 0 {
        println!("  {label}: empty");
    }
}

/// The documented read call. Gives nothing on Windows 11 in this test.
fn api_probe(path: &str) {
    println!("== documented call for {path}");
    let mut aumid = None;
    match shell_item(path) {
        Ok(item) => {
            if let Some(id) = aumid_of(&item) {
                println!("  AUMID on file: {id}");
                aumid = Some(id);
            } else {
                println!("  AUMID on file: (none)");
            }
            dump_list(&item, "recent", ADLT_RECENT, aumid.as_deref());
            dump_list(&item, "frequent", ADLT_FREQUENT, aumid.as_deref());
        }
        Err(e) => {
            println!("  not a shell item -> {}", err(e));
            return;
        }
    }
    let Some(aumid) = aumid else {
        return;
    };
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(aumid.as_str())) };
    let path = format!(r"shell:AppsFolder\{aumid}");
    if let Ok(item) = shell_item(&path) {
        dump_list(&item, "recent", ADLT_RECENT, Some(&aumid));
        dump_list(&item, "frequent", ADLT_FREQUENT, Some(&aumid));
    }
}

// ------------------------------------------------------------- main -------

fn crc_self_test() {
    // CRC-64/XZ of "123456789" is 0x995DC9BBDF1939FA.
    println!(
        "crc64/xz   {:016x} (want 995dc9bbdf1939fa)",
        crc64_reflected(b"123456789", 0xC96C_5795_D787_0F42, u64::MAX, u64::MAX)
    );
    // CRC-64/ECMA-182 of "123456789" is 0x6C40DF5F0B497347.
    println!(
        "crc64/ecma {:016x} (want 6c40df5f0b497347)",
        crc64_msb(b"123456789", 0x42F0_E1EB_A9EA_3693, 0, 0)
    );
}

/// Check the app-id hash against published pairs.
fn known_vectors() {
    let cases: [(&str, &str); 3] = [
        (
            r"C:\PROGRAM FILES (X86)\GOOGLE\CHROME\APPLICATION\CHROME.EXE",
            "5d696d521de238c3",
        ),
        ("MICROSOFT.WINDOWS.EXPLORER", "f01b4d95cf55d32a"),
        ("Microsoft.Windows.Explorer", "f01b4d95cf55d32a"),
    ];
    for (text, want) in cases {
        let got = app_hash(text);
        println!(
            "{} {got} want {want}  <- {text}",
            if got == want { "ok  " } else { "MISS" }
        );
    }
}

fn print_hashes(id: &str) {
    println!("  app id (upper utf16): {}", app_hash(id));
    for cand in candidates(id) {
        println!("  {:<16} {cand}", app_hash(&cand));
    }
}

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("--crc") => return crc_self_test(),
        Some("--vectors") => return known_vectors(),
        Some("--hash") => {
            if let Some(id) = args.get(1) {
                return print_hashes(id);
            }
        }
        Some("--store") => {
            if let Some(id) = args.get(1) {
                return read_store(id);
            }
        }
        Some("--api") => return api_probe(args.get(1).map(|s| s.as_str()).unwrap_or("")),
        Some("--win") => return look_at_windows(args.get(1).map(|s| s.as_str()).unwrap_or("")),
        Some("--custom") => return read_custom(args.get(1).map(|s| s.as_str()).unwrap_or("")),
        Some("--links") => return list_links(),
        _ => {}
    }
    println!("usage: --store <exe or app id> | --api <exe> | --hash <text> | --crc | --vectors");
}
