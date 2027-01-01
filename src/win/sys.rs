//! Small wrappers over the Windows calls the app needs.
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::ProcessStatus::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Shell::*;

pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn from_wide(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

fn registry(root: HKEY, key: &str, value: &str) -> Option<PathBuf> {
    let mut buf = [0u16; 520];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(root, wide(key).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    (r == 0).then(|| PathBuf::from(from_wide(&buf).replace('/', "\\")))
}

/// Such as "11 24H2 (build 26100)".
pub fn windows_version() -> String {
    let get = |v: &str| registry(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", v).map(|p| p.to_string_lossy().into_owned());
    let build = get("CurrentBuildNumber").unwrap_or_else(|| "unknown".into());
    let name = if build.parse().is_ok_and(|b: u32| b >= 22000) { "11" } else { "10" };
    format!("{name} {} (build {build})", get("DisplayVersion").unwrap_or_default()).replace("  ", " ")
}

/// Deadlock's settings for the Steam account signed in now.
pub fn deadlock_settings() -> Option<PathBuf> {
    let (mut id, mut size) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide("Software\\Valve\\Steam\\ActiveProcess").as_ptr(), wide("ActiveUser").as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&mut id as *mut u32).cast(), &mut size) };
    dmm::steam::settings_file(&steam_roots(), Some(id).filter(|i| r == 0 && *i != 0))
}

pub fn steam_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [
        registry(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath"),
        registry(HKEY_LOCAL_MACHINE, "SOFTWARE\\WOW6432Node\\Valve\\Steam", "InstallPath"),
    ]
    .into_iter()
    .flatten()
    .collect();
    out.push(PathBuf::from("C:\\Program Files (x86)\\Steam"));
    out
}

pub fn game_running() -> bool {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 && !found {
            let name = from_wide(&e.szExeFile).to_ascii_lowercase();
            found = name == "deadlock.exe" || name == "project8.exe";
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
        found
    }
}

/// Milliseconds since this process was created.
pub fn since_launch_ms() -> f64 {
    unsafe {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut made, mut a, mut b, mut c, mut now) = (zero, zero, zero, zero, zero);
        GetProcessTimes(GetCurrentProcess(), &mut made, &mut a, &mut b, &mut c);
        windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime(&mut now);
        let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64;
        (v(now) - v(made)) / 10_000.0
    }
}

/// (working set, private bytes) in bytes.
pub fn memory() -> (usize, usize) {
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        let size = std::mem::size_of_val(&c) as u32;
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(), size);
        (c.WorkingSetSize, c.PrivateUsage)
    }
}

/// Opens a web page, folder or steam:// link with whatever handles it.
pub fn open(target: impl AsRef<std::ffi::OsStr>) -> bool {
    let r = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(target).as_ptr(), null(), null(), 1) };
    r as usize > 32
}

/// Starts a game through Steam: by its link, or directly if that isn't set up.
pub fn launch(app: u32) -> bool {
    if open(format!("steam://rungameid/{app}")) {
        return true;
    }
    steam_roots().iter().map(|r| r.join("steam.exe")).filter(|p| p.is_file()).any(|exe| {
        let r = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&exe).as_ptr(), wide(format!("-applaunch {app}")).as_ptr(), null(), 1) };
        r as usize > 32
    })
}

pub fn set_clipboard(hwnd: HWND, text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    let w = wide(text);
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        let p = GlobalLock(mem) as *mut u16;
        let ok = !p.is_null() && {
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            GlobalUnlock(mem);
            !SetClipboardData(CF_UNICODETEXT, mem).is_null()
        };
        CloseClipboard();
        ok
    }
}

pub fn clipboard(hwnd: HWND) -> String {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return String::new();
        }
        let mem = GetClipboardData(13);
        let p = if mem.is_null() { std::ptr::null_mut() } else { GlobalLock(mem) as *const u16 as *mut u16 };
        let mut out = String::new();
        if !p.is_null() {
            // No crosshair list is longer than this.
            let n = (GlobalSize(mem) / 2).min(1 << 16);
            let text = std::slice::from_raw_parts(p, n);
            out = String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(n)]);
            GlobalUnlock(mem);
        }
        CloseClipboard();
        out
    }
}

pub fn pick_folder(hwnd: HWND, title: &str) -> Option<PathBuf> {
    let title = wide(title);
    unsafe {
        let mut info: BROWSEINFOW = std::mem::zeroed();
        info.hwndOwner = hwnd;
        info.lpszTitle = title.as_ptr();
        info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let list = SHBrowseForFolderW(&info);
        if list.is_null() {
            return None;
        }
        let mut path = [0u16; 520];
        let ok = SHGetPathFromIDListW(list, path.as_mut_ptr());
        windows_sys::Win32::System::Com::CoTaskMemFree(list.cast());
        (ok != 0).then(|| PathBuf::from(from_wide(&path)))
    }
}

/// `filter` looks like "Mods\0*.vpk;*.zip\0".
pub fn pick_files(hwnd: HWND, filter: &str) -> Vec<PathBuf> {
    let filter = wide(filter);
    let mut buf = vec![0u16; 32 * 1024];
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = hwnd;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.Flags = OFN_ALLOWMULTISELECT | OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut o) == 0 {
            return Vec::new();
        }
    }
    // One file: a full path. Several: the folder, then each name.
    let parts: Vec<String> = buf.split(|&c| c == 0).take_while(|p| !p.is_empty()).map(String::from_utf16_lossy).collect();
    match parts.len() {
        0 => Vec::new(),
        1 => vec![PathBuf::from(&parts[0])],
        _ => parts[1..].iter().map(|n| Path::new(&parts[0]).join(n)).collect(),
    }
}

pub fn save_file(hwnd: HWND, name: &str, filter: &str, ext: &str) -> Option<PathBuf> {
    let filter = wide(filter);
    let ext = wide(ext);
    let mut buf = vec![0u16; 1024];
    for (i, c) in name.encode_utf16().take(200).enumerate() {
        buf[i] = c;
    }
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = hwnd;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrDefExt = ext.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.Flags = OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;
        (GetSaveFileNameW(&mut o) != 0).then(|| PathBuf::from(from_wide(&buf)))
    }
}
