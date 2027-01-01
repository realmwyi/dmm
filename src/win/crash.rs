//! Catches crashes and shows them from a fresh copy of the app, since the
//! crashed one can't be trusted to draw anything.
use super::sys::{self, wide};
use dmm::crash::{self, Report};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const MODE: &str = "--crash";
static DATA: OnceLock<PathBuf> = OnceLock::new();

/// Marks this copy as running and catches its crashes. True if the last one
/// didn't close properly.
pub fn begin(data: &Path) -> bool {
    let _ = DATA.set(data.to_path_buf());
    std::panic::set_hook(Box::new(caught));
    let up = unsafe { GetTickCount64() } / 1000;
    crash::mark_running(data, dmm::util::now().saturating_sub(up))
}

/// A normal end, or Windows shutting down.
pub fn end() {
    if let Some(data) = DATA.get() {
        crash::mark_closed(data);
    }
}

/// Runs on the crashing thread. Uses nothing of the app but its folder.
fn caught(info: &std::panic::PanicHookInfo) {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Ordering::SeqCst) {
        // Another thread is already reporting and will end the process.
        std::thread::sleep(std::time::Duration::from_secs(10));
        return;
    }
    let Some(data) = DATA.get() else { return };
    let what = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into());
    let place = info.location().map(|l| format!(" ({}:{})", l.file(), l.line())).unwrap_or_default();
    let names: Vec<String> = [std::env::var("USERNAME").ok(), std::env::var_os("USERPROFILE").and_then(|p| Some(Path::new(&p).file_name()?.to_string_lossy().into_owned()))].into_iter().flatten().collect();
    let (doing, file) = crash::current().map_or((None, None), |(d, f)| (Some(d), f));
    let report = Report { version: env!("CARGO_PKG_VERSION").into(), windows: sys::windows_version(), doing, file, error: format!("{what}{place}") };
    let log = crash::save(data, &crash::hide_user(&report.text(), &names));
    // If that fails, the marker stays and the next start mentions it.
    if start(&[MODE, log.as_deref().unwrap_or("")]) {
        end();
    }
    unsafe { TerminateProcess(GetCurrentProcess(), 101) };
}

/// Starts another copy of this app.
fn start(args: &[&str]) -> bool {
    let Some(child) = std::env::current_exe().ok().and_then(|exe| std::process::Command::new(exe).args(args).spawn().ok()) else { return false };
    unsafe { AllowSetForegroundWindow(child.id()) };
    true
}

const REOPEN: i32 = 101;
const COPY: i32 = 102;
const CLOSE: i32 = 103;

/// The crash screen: a plain Windows dialog. Reads one log and nothing else.
pub fn show(data: &Path, log: &str) {
    let report = crash::read(data, log);
    let text = report.as_ref().map_or("Something went wrong.".into(), Report::explain);
    let details = report.map_or("No details were saved.".into(), |r| r.text());
    if choose(&text, &details) == REOPEN {
        start(&[]);
    }
}

fn choose(text: &str, details: &str) -> i32 {
    type Dialog = unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut i32) -> i32;
    let (title, head, body, more) = (wide("DMM"), wide("DMM crashed"), wide(text), wide(details.trim_end()));
    let (show, hide) = (wide("Details"), wide("Hide details"));
    let labels = [(REOPEN, wide("Reopen DMM")), (COPY, wide("Copy details")), (CLOSE, wide("Close"))];
    let buttons: Vec<TASKDIALOG_BUTTON> = labels.iter().map(|(id, l)| TASKDIALOG_BUTTON { nButtonID: *id, pszButtonText: l.as_ptr() }).collect();
    unsafe {
        let library = LoadLibraryExW(wide("comctl32.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if let Some(f) = GetProcAddress(library, c"TaskDialogIndirect".as_ptr().cast()) {
            let dialog: Dialog = std::mem::transmute(f);
            let mut c: TASKDIALOGCONFIG = std::mem::zeroed();
            c.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
            c.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
            c.pszWindowTitle = title.as_ptr();
            c.Anonymous1.pszMainIcon = TD_ERROR_ICON;
            c.pszMainInstruction = head.as_ptr();
            c.pszContent = body.as_ptr();
            c.cButtons = buttons.len() as u32;
            c.pButtons = buttons.as_ptr();
            // Harmless if Enter was being pressed during the crash.
            c.nDefaultButton = COPY;
            c.pszExpandedInformation = more.as_ptr();
            c.pszCollapsedControlText = show.as_ptr();
            c.pszExpandedControlText = hide.as_ptr();
            c.pfCallback = Some(clicked);
            c.lpCallbackData = &details as *const &str as isize;
            let mut button = CLOSE;
            if dialog(&c, &mut button, null_mut(), null_mut()) == 0 {
                return button;
            }
        }
        let all = wide(format!("DMM crashed. {text}\n\n{details}\nReopen DMM?"));
        if MessageBoxW(null_mut(), all.as_ptr(), title.as_ptr(), MB_ICONERROR | MB_YESNO | MB_DEFBUTTON2) == IDYES { REOPEN } else { CLOSE }
    }
}

unsafe extern "system" fn clicked(hwnd: HWND, msg: u32, wp: WPARAM, _: LPARAM, data: isize) -> i32 {
    if msg != TDN_BUTTON_CLICKED as u32 || wp as i32 != COPY {
        return 0;
    }
    let details = *(data as *const &str);
    let note = wide(if sys::set_clipboard(hwnd, details) { "Details copied" } else { "Couldn't copy the details" });
    SendMessageW(hwnd, TDM_SET_ELEMENT_TEXT as u32, TDE_FOOTER as usize, note.as_ptr() as LPARAM);
    // Stay open.
    1
}

