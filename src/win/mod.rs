//! The window, its state and the message loop.
mod actions;
mod aim;
mod crash;
mod downloads;
mod gfx;
mod img;
mod net;
mod sys;
mod views;

use dmm::crosshair::Look;
use dmm::core::{Core, Survey};
use dmm::gamebanana as gb;
use gfx::{Canvas, R};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use sys::wide;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_JOB: u32 = WM_APP + 1;
const WM_START: u32 = WM_APP + 2;
const TIMER_WATCH: usize = 1;
const TIMER_SEARCH: usize = 2;
const TIMER_MEASURE: usize = 3;
const TIMER_BUSY: usize = 4;

pub type Act = Rc<dyn Fn(&mut App)>;
pub fn act(f: impl Fn(&mut App) + 'static) -> Act {
    Rc::new(f)
}
type Done = Box<dyn FnOnce(&mut App) + Send>;
/// A change to the library, and what to do on screen once it is finished.
type Change = Box<dyn FnOnce(&mut Core) -> Done + Send>;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Mods,
    Heroes,
    Browse,
    Perf,
    Aim,
    Downloads,
    Settings,
}

pub struct Menu {
    pub x: i32,
    pub y: i32,
    /// (label, checked, action)
    pub items: Vec<(String, bool, Act)>,
}

pub struct Dialog {
    pub text: String,
    /// Starting text when it asks for some.
    pub input: Option<String>,
    /// The first is the main one, triggered by Enter.
    pub buttons: Vec<(String, Act)>,
    /// Enter does nothing, so it can't be agreed to by accident.
    pub careful: bool,
}

pub struct Detail {
    pub item: gb::Item,
    pub page: Option<gb::Page>,
    pub posts: Option<Vec<(String, String)>>,
    pub error: Option<String>,
}

pub struct Browse {
    pub items: Vec<gb::Item>,
    pub page: u32,
    pub more: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub kind: &'static str,
    pub category: Option<gb::Category>,
    pub hero: Option<gb::Category>,
    pub sort: gb::Sort,
    pub categories: Vec<gb::Category>,
    pub heroes: Vec<gb::Category>,
    pub detail: Option<Detail>,
    /// Looking for performance configs rather than mods.
    pub configs: bool,
    /// Bumped on every new search so late answers are dropped.
    pub seq: u64,
    pub started: bool,
}

pub struct Drag {
    pub id: String,
    pub from_y: i32,
    pub moving: bool,
}

/// The crosshair being edited.
pub struct Aim {
    pub id: String,
    pub look: Look,
    /// Which backdrop it is shown on.
    pub backdrop: usize,
    /// The slider being dragged and its track.
    pub slide: Option<(usize, R)>,
    /// That heroes can have their own crosshair was said this run.
    pub told: bool,
}

pub struct App {
    pub core: Core,
    pub aim: Aim,
    pub hwnd: HWND,
    pub canvas: Canvas,
    pub api: String,
    /// The question about mods that were there before came up this run.
    pub asked: bool,
    pub tab: Tab,
    pub hits: Vec<(R, Act)>,
    /// Rows that can be dragged or right-clicked: (area, mod id, load position).
    pub rows: Vec<(R, String, usize)>,
    pub mouse: (i32, i32),
    pub scroll: i32,
    pub max_scroll: i32,
    pub menu: Option<Menu>,
    pub dialog: Option<Dialog>,
    /// Shown one after another, so none is lost.
    dialogs: VecDeque<Dialog>,
    pub status: String,
    /// What the jobs the player waits for are doing.
    pub busy: Option<String>,
    tasks: u32,
    changes: VecDeque<Change>,
    /// When the change being made started.
    changing: Option<std::time::Instant>,
    closing: bool,
    /// Closing was confirmed although downloads are running.
    quit: bool,
    pub downloads: Vec<downloads::Download>,
    next_download: u32,
    /// Mods being installed or updated, so a second click does nothing.
    pub pending: HashSet<String>,
    pub search: HWND,
    pub input: HWND,
    pub drag: Option<Drag>,
    pub updates: HashMap<String, Vec<gb::File>>,
    pub survey: Survey,
    /// When gameinfo.gi was last seen changed, to notice game updates.
    pub stamp: Option<std::time::SystemTime>,
    pub browse: Browse,
    pub thumbs: HashMap<String, Option<img::Img>>,
    pub dmm_dirs: Vec<PathBuf>,
    /// Work that opens a Windows dialog, run once the app isn't borrowed.
    later: Vec<Box<dyn FnOnce()>>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app unless it is already in use further up the stack.
pub fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    let (out, later) = APP.with(|a| {
        let Ok(mut guard) = a.try_borrow_mut() else { return (None, Vec::new()) };
        let Some(app) = guard.as_mut() else { return (None, Vec::new()) };
        let out = f(app);
        (Some(out), std::mem::take(&mut app.later))
    });
    later.into_iter().for_each(|l| l());
    out
}

impl App {
    pub fn redraw(&self) {
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    pub fn later(&mut self, f: impl FnOnce() + 'static) {
        self.later.push(Box::new(f));
    }

    pub fn show(&mut self, d: Dialog) {
        self.dialogs.push_back(d);
        self.next_dialog();
    }

    fn next_dialog(&mut self) {
        if self.dialog.is_none() {
            self.dialog = self.dialogs.pop_front();
            if self.dialog.is_some() {
                self.menu = None;
            }
            if let Some(text) = self.dialog.as_ref().and_then(|d| d.input.as_ref()) {
                unsafe {
                    SetWindowTextW(self.input, wide(text).as_ptr());
                    // EM_SETSEL: select the old text so typing replaces it.
                    SendMessageW(self.input, 0x00B1, 0, -1);
                    // Already on screen when one question follows another.
                    if IsWindowVisible(self.input) != 0 {
                        SetFocus(self.input);
                    }
                }
            }
        }
        self.redraw();
    }

    pub fn alert(&mut self, text: &str) {
        self.show(Dialog { text: text.to_string(), input: None, buttons: vec![("OK".into(), act(|_| {}))], careful: false });
    }

    pub fn confirm(&mut self, text: &str, yes: &str, f: impl Fn(&mut App) + 'static) {
        self.show(Dialog { text: text.to_string(), input: None, buttons: vec![(yes.to_string(), act(f)), ("Cancel".into(), act(|_| {}))], careful: false });
    }

    pub fn ask(&mut self, text: &str, initial: &str, yes: &str, f: impl Fn(&mut App, String) + 'static) {
        let ok = act(move |a: &mut App| {
            let text = window_text(a.input);
            f(a, text);
        });
        self.show(Dialog { text: text.to_string(), input: Some(initial.to_string()), buttons: vec![(yes.to_string(), ok), ("Cancel".into(), act(|_| {}))], careful: false });
    }

    pub fn press(&mut self, button: usize) {
        let Some(d) = self.dialog.take() else { return };
        if let Some((_, f)) = d.buttons.get(button) {
            f(self);
        }
        self.next_dialog();
    }

    /// Changes the library or the game folder off the UI thread, one change at
    /// a time and in order. Nothing else may write to `core`.
    pub fn change<T: Send + 'static>(&mut self, work: impl FnOnce(&mut Core) -> dmm::Result<T> + Send + 'static, done: impl FnOnce(&mut App, dmm::Result<T>) + Send + 'static) {
        self.changes.push_back(Box::new(move |c| {
            let out = work(c);
            Box::new(move |a: &mut App| done(a, out))
        }));
        self.next_change();
    }

    /// A change that only has something to say when it fails.
    pub fn edit(&mut self, work: impl FnOnce(&mut Core) -> dmm::Result<()> + Send + 'static) {
        self.change(work, |a, r| {
            if let Err(e) = r {
                a.alert(&e);
            }
        });
    }

    fn next_change(&mut self) {
        if self.changing.is_some() {
            return;
        }
        let Some(change) = self.changes.pop_front() else { return };
        self.changing = Some(std::time::Instant::now());
        // Only changes that take a while are worth a word.
        unsafe { SetTimer(self.hwnd, TIMER_BUSY, 300, None) };
        let report = self.reporter();
        let mut core = self.core.clone();
        std::thread::spawn(move || {
            let doing = dmm::crash::doing("applying changes", None);
            let done = change(&mut core);
            drop(doing);
            let survey = core.survey();
            report.send(Box::new(move |a: &mut App| {
                a.core = core;
                a.survey = survey;
                a.stamp = a.gameinfo_stamp();
                a.changing = None;
                unsafe { KillTimer(a.hwnd, TIMER_BUSY) };
                done(a);
                a.next_change();
                if a.closing && a.changing.is_none() {
                    unsafe { PostMessageW(a.hwnd, WM_CLOSE, 0, 0) };
                }
            }));
        });
    }

    /// The line to show while the player waits for something.
    pub fn working(&self) -> Option<String> {
        let slow = self.changing.is_some_and(|t| t.elapsed().as_millis() >= 250);
        self.busy.clone().or_else(|| self.download_line()).or(slow.then(|| "Applying changes".to_string()))
    }

    fn reporter(&self) -> Reporter {
        Reporter { tx: self.tx.clone(), hwnd: self.hwnd as isize }
    }

    /// Runs `work` off the UI thread, then `done` back on it.
    pub fn job<T: Send + 'static>(&mut self, work: impl FnOnce(&Reporter) -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        let report = self.reporter();
        std::thread::spawn(move || {
            let out = work(&report);
            report.send(Box::new(move |a: &mut App| done(a, out)));
        });
        self.redraw();
    }

    /// A job the player waits for, named in the status line.
    pub fn task<T: Send + 'static>(&mut self, label: &str, work: impl FnOnce(&Reporter) -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        self.busy = Some(label.to_string());
        self.status.clear();
        self.tasks += 1;
        let mut first = label.chars();
        let what: String = first.next().map(|c| c.to_ascii_lowercase()).into_iter().chain(first).collect();
        let work = move |r: &Reporter| {
            let _doing = dmm::crash::doing(&what, None);
            work(r)
        };
        self.job(work, move |a, out| {
            a.tasks -= 1;
            if a.tasks == 0 {
                a.busy = None;
            }
            done(a, out);
        });
    }

    fn drain(&mut self) {
        while let Ok(done) = self.rx.try_recv() {
            done(self);
        }
        self.redraw();
    }
}

pub struct Reporter {
    tx: Sender<Done>,
    hwnd: isize,
}

impl Reporter {
    fn send(&self, d: Done) {
        if self.tx.send(d).is_ok() {
            unsafe { PostMessageW(self.hwnd as HWND, WM_JOB, 0, 0) };
        }
    }

    pub fn status(&self, s: String) {
        self.send(Box::new(move |a: &mut App| a.busy = Some(s)));
    }

    pub fn then(&self, f: impl FnOnce(&mut App) + Send + 'static) {
        self.send(Box::new(f));
    }
}

pub fn window_text(h: HWND) -> String {
    let mut buf = vec![0u16; 8192];
    unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    sys::from_wide(&buf)
}

/// Puts the theme and the speed limit to use.
pub fn apply_settings(hwnd: HWND, s: &dmm::model::Settings) {
    gfx::set_theme(&s.theme);
    net::LIMIT.store(s.limit_kb, std::sync::atomic::Ordering::Relaxed);
    // Title bar in the theme's shade: DWMWA_USE_IMMERSIVE_DARK_MODE.
    let dark = gfx::th().dark as i32;
    unsafe { DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4) };
}

fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DMM_DATA") {
        return d.into();
    }
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("DMM")
}

unsafe fn child_edit(parent: HWND, font: HFONT, hint: &str) -> HWND {
    let h = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), WS_CHILD | ES_AUTOHSCROLL as u32, 0, 0, 10, 10, parent, null_mut(), GetModuleHandleW(null()), null());
    SendMessageW(h, WM_SETFONT, font as usize, 1);
    // EM_SETCUEBANNER
    let hint = wide(hint);
    SendMessageW(h, 0x1501, 1, hint.as_ptr() as LPARAM);
    h
}

pub fn run() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == crash::MODE) {
        return crash::show(&data_dir(), &args.next().unwrap_or_default().to_string_lossy());
    }
    let mut marks = vec![("main", sys::since_launch_ms())];
    let mut mark = |name: &'static str| marks.push((name, sys::since_launch_ms()));
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = wide("dmm-main");
        // One copy at a time, so two can't write over each other.
        let data = data_dir();
        CreateMutexW(null(), 0, wide(format!("dmm-{}", dmm::core::hash(&data.to_string_lossy().to_lowercase()))).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let other = FindWindowW(class.as_ptr(), null());
            if !other.is_null() {
                ShowWindow(other, SW_RESTORE);
                SetForegroundWindow(other);
            }
            return;
        }
        let unclean = crash::begin(&data);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: LoadIconW(instance, 1 as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        mark("setup");
        let scale = GetDpiForSystem() as f32 / 96.0;
        let (w, h) = ((860.0 * scale) as i32, (600.0 * scale) as i32);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("DMM").as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, w, h, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() {
            return crash::end();
        }
        mark("window");
        let on = 1i32;
        // No opening animation: DWMWA_TRANSITIONS_FORCEDISABLED.
        DwmSetWindowAttribute(hwnd, 3, (&on as *const i32).cast(), 4);

        let loaded = Core::load(&data, sys::game_running);
        let (core, warning) = match loaded {
            Ok(v) => v,
            Err(e) => {
                MessageBoxW(hwnd, wide(e).as_ptr(), wide("DMM").as_ptr(), MB_ICONERROR);
                return crash::end();
            }
        };
        mark("state");
        apply_settings(hwnd, &core.state.settings);
        let canvas = Canvas::new(scale);
        let search = child_edit(hwnd, canvas.font(gfx::Font::Normal), "Search");
        let input = child_edit(hwnd, canvas.font(gfx::Font::Normal), "");
        let (tx, rx) = channel();
        let api = std::env::var("DMM_API").ok().filter(|a| a.starts_with("http://127.0.0.1")).unwrap_or_else(|| gb::API.to_string());
        let mut app = App {
            core,
            aim: Aim { id: String::new(), look: Look::default(), backdrop: 0, slide: None, told: false },
            hwnd,
            canvas,
            api,
            asked: false,
            tab: Tab::Mods,
            hits: Vec::new(),
            rows: Vec::new(),
            mouse: (-1, -1),
            scroll: 0,
            max_scroll: 0,
            menu: None,
            dialog: None,
            status: String::new(),
            busy: None,
            dialogs: VecDeque::new(),
            tasks: 0,
            changes: VecDeque::new(),
            changing: None,
            closing: false,
            quit: false,
            downloads: Vec::new(),
            next_download: 0,
            pending: HashSet::new(),
            search,
            input,
            drag: None,
            updates: HashMap::new(),
            survey: Survey::default(),
            stamp: None,
            browse: Browse { items: Vec::new(), page: 0, more: false, loading: false, error: None, kind: "Mod", category: None, hero: None, sort: gb::Sort::Popular, categories: Vec::new(), heroes: Vec::new(), detail: None, configs: false, seq: 0, started: false },
            thumbs: HashMap::new(),
            dmm_dirs: Vec::new(),
            later: Vec::new(),
            tx,
            rx,
        };
        if let Some(w) = warning {
            app.alert(&w);
        }
        if unclean {
            app.alert("DMM didn't close properly last time.");
        }
        APP.with(|a| *a.borrow_mut() = Some(app));
        DragAcceptFiles(hwnd, 1);
        mark("controls");
        ShowWindow(hwnd, SW_SHOWDEFAULT);
        mark("shown");
        UpdateWindow(hwnd);
        if let Ok(path) = std::env::var("DMM_TIMING") {
            let painted = sys::since_launch_ms();
            let steps: Vec<String> = marks.iter().map(|m| format!("{}={:.1}", m.0, m.1)).collect();
            let _ = std::fs::write(&path, format!("first_paint_ms={painted:.1}\nsteps={}\n", steps.join(" ")));
            SetTimer(hwnd, TIMER_MEASURE, 2000, None);
        }
        // Everything slower happens after the window is on screen.
        PostMessageW(hwnd, WM_START, 0, 0);
        SetTimer(hwnd, TIMER_WATCH, 2000, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN && with(|a| a.key(msg.wParam as u16)) == Some(true) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        crash::end();
    }
}

impl App {
    /// Returns true when the key was used.
    fn key(&mut self, vk: u16) -> bool {
        if vk == VK_ESCAPE {
            if self.dialog.take().is_some() {
                self.next_dialog();
            } else if self.menu.take().is_none() {
                self.browse.detail = None;
            }
        } else if vk == VK_RETURN && self.dialog.is_some() {
            if !self.dialog.as_ref().is_some_and(|d| d.careful) {
                self.press(0);
            }
        } else if vk == VK_RETURN && self.tab == Tab::Browse && unsafe { GetFocus() } == self.search {
            unsafe { KillTimer(self.hwnd, TIMER_SEARCH) };
            self.search_store();
        } else {
            return false;
        }
        self.redraw();
        true
    }

    fn mouse_down(&mut self, x: i32, y: i32) {
        unsafe { SetFocus(self.hwnd) };
        self.mouse = (x, y);
        let hit = self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1.clone());
        if let Some(menu) = self.menu.take().filter(|_| self.dialog.is_none()) {
            // A click outside an open menu only closes it.
            if self.menu_contains(&menu, x, y) {
                if let Some(f) = hit {
                    f(self);
                }
            }
        } else if let Some(f) = hit {
            f(self);
        } else if self.dialog.is_none() && self.tab == Tab::Mods {
            if let Some((_, id, _)) = self.rows.iter().find(|r| r.0.has(x, y)) {
                self.drag = Some(Drag { id: id.clone(), from_y: y, moving: false });
                unsafe { SetCapture(self.hwnd) };
            }
        }
        self.redraw();
    }

    /// Load position a dragged row would land at.
    pub fn drop_target(&self) -> Option<(usize, i32)> {
        let y = self.mouse.1;
        let after = self.rows.iter().find(|r| y < r.0.y + r.0.h / 2);
        match after {
            Some(r) => Some((r.2, r.0.y)),
            None => self.rows.last().map(|r| (r.2 + 1, r.0.y + r.0.h)),
        }
    }

    fn mouse_up(&mut self) {
        unsafe { ReleaseCapture() };
        if self.aim.slide.take().is_some() {
            self.keep_aim();
        }
        let Some(d) = self.drag.take() else { return };
        if d.moving && window_text(self.search).is_empty() {
            if let Some((to, _)) = self.drop_target() {
                let from = self.core.profile().mods.iter().position(|e| e.id == d.id).unwrap_or(0);
                self.edit(move |c| c.reorder(&d.id, if to > from { to - 1 } else { to }));
            }
        }
        self.redraw();
    }

    fn drop_files(&mut self, files: Vec<PathBuf>) {
        for f in files {
            self.open_file(f);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xffff) as i16 as i32;
    let y = (lp >> 16 & 0xffff) as i16 as i32;
    let handled = match msg {
        WM_PAINT => with(|a| {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            a.canvas.resize(rc.right, rc.bottom);
            a.paint();
            a.canvas.present(dc);
            EndPaint(hwnd, &ps);
        }),
        WM_ERASEBKGND => return 1,
        WM_SIZE => with(|a| a.redraw()),
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            with(|a| {
                a.canvas = Canvas::new((wp & 0xffff) as f32 / 96.0);
                for e in [a.search, a.input] {
                    SendMessageW(e, WM_SETFONT, a.canvas.font(gfx::Font::Normal) as usize, 1);
                }
            });
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            Some(())
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            let s = GetDpiForWindow(hwnd) as f32 / 96.0;
            info.ptMinTrackSize = POINT { x: (720.0 * s) as i32, y: (420.0 * s) as i32 };
            Some(())
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => with(|a| a.mouse_down(x, y)),
        WM_LBUTTONUP => with(|a| a.mouse_up()),
        WM_RBUTTONUP => with(|a| {
            if a.dialog.is_none() && a.tab == Tab::Mods {
                if let Some(id) = a.rows.iter().find(|r| r.0.has(x, y)).map(|r| r.1.clone()) {
                    a.mouse = (x, y);
                    a.row_menu(&id);
                }
            }
        }),
        WM_MOUSEMOVE => with(|a| {
            let before = a.hits.iter().rposition(|h| h.0.has(a.mouse.0, a.mouse.1));
            let row = a.rows.iter().position(|r| r.0.has(a.mouse.0, a.mouse.1));
            a.mouse = (x, y);
            // Without the button the release went elsewhere.
            if a.aim.slide.is_some() && wp & 1 == 0 {
                a.mouse_up();
            } else if a.aim.slide.is_some() {
                a.slide_to(x);
            } else if let Some(d) = &mut a.drag {
                d.moving |= (y - d.from_y).abs() > 4;
                a.redraw();
            } else if before != a.hits.iter().rposition(|h| h.0.has(x, y)) || row != a.rows.iter().position(|r| r.0.has(x, y)) {
                a.redraw();
            }
        }),
        WM_MOUSEWHEEL => with(|a| {
            let delta = (wp >> 16) as i16 as i32;
            let step = a.canvas.px(84);
            a.scroll = (a.scroll - delta * step / 120).clamp(0, a.max_scroll);
            a.menu = None;
            a.redraw();
        }),
        WM_COMMAND => {
            // EN_CHANGE from the search box.
            if wp >> 16 == 0x0300 {
                with(|a| {
                    if lp as HWND == a.search {
                        if a.tab == Tab::Browse {
                            SetTimer(hwnd, TIMER_SEARCH, 450, None);
                        } else {
                            a.scroll = 0;
                        }
                        a.redraw();
                    }
                });
            }
            Some(())
        }
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            let t = gfx::th();
            SetTextColor(dc, gfx::colorref(t.text));
            SetBkColor(dc, gfx::colorref(t.raised));
            // The stock brush takes its colour from the device.
            SetDCBrushColor(dc, gfx::colorref(t.raised));
            return GetStockObject(DC_BRUSH) as LRESULT;
        }
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            let files: Vec<PathBuf> = (0..count)
                .map(|i| {
                    let mut buf = vec![0u16; 1024];
                    DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
                    PathBuf::from(sys::from_wide(&buf))
                })
                .collect();
            DragFinish(drop);
            SetForegroundWindow(hwnd);
            with(|a| a.drop_files(files))
        }
        WM_JOB => with(|a| a.drain()),
        WM_START => with(|a| a.start()),
        WM_ACTIVATEAPP => {
            if wp != 0 {
                with(|a| a.watch_game());
            }
            None
        }
        WM_CLOSE if with(|a| {
            let ask = a.active_downloads() > 0 && !a.quit;
            if ask {
                a.confirm("Downloads are still running. Stop them and close?", "Close", |a| {
                    a.quit = true;
                    unsafe { PostMessageW(a.hwnd, WM_CLOSE, 0, 0) };
                });
            }
            ask
        }) == Some(true) => Some(()),
        // Finish a change before closing.
        WM_CLOSE if with(|a| {
            a.closing = a.changing.is_some();
            a.closing
        }) == Some(true) => Some(()),
        WM_ENDSESSION => {
            // Windows shuts down or restarts, and may end the app any moment.
            if wp != 0 {
                crash::end();
            }
            Some(())
        }
        WM_TIMER => {
            match wp {
                TIMER_WATCH => {
                    with(|a| {
                        // A finished download may be waiting for the game to close.
                        if a.downloads.iter().any(|d| d.held()) {
                            a.pump();
                        }
                        if a.changing.is_none() && (a.core.game_running() != a.survey.running || a.gameinfo_stamp() != a.stamp) {
                            a.watch_game();
                        }
                    });
                }
                TIMER_BUSY => {
                    KillTimer(hwnd, TIMER_BUSY);
                    with(|a| a.redraw());
                }
                TIMER_SEARCH => {
                    KillTimer(hwnd, TIMER_SEARCH);
                    with(|a| a.search_store());
                }
                TIMER_MEASURE => {
                    KillTimer(hwnd, TIMER_MEASURE);
                    if let Ok(path) = std::env::var("DMM_TIMING") {
                        let (ws, private) = sys::memory();
                        let text = std::fs::read_to_string(&path).unwrap_or_default();
                        let _ = std::fs::write(&path, format!("{text}working_set_mb={:.1}\nprivate_mb={:.1}\n", ws as f64 / 1e6, private as f64 / 1e6));
                        DestroyWindow(hwnd);
                    }
                }
                _ => {}
            }
            Some(())
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            Some(())
        }
        _ => None,
    };
    match handled {
        Some(()) => 0,
        None => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
