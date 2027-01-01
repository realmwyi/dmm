//! The download queue: progress, pause, cancel and the checks on each file.
use super::{net, sys, App, Reporter};
use dmm::core::{stage, Staged};
use dmm::gamebanana as gb;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_SIZE: u64 = 4 << 30;
const AT_ONCE: usize = 2;
const TRIES: u32 = 4;
/// The error of a download the player cancelled; not worth an alert.
pub const CANCELLED: &str = "Cancelled";

const GO: u8 = 0;
const PAUSE: u8 = 1;
const CANCEL: u8 = 2;

pub enum Got {
    Mod(Staged),
    Config(PathBuf),
}

#[derive(Clone, PartialEq)]
pub enum Phase {
    Waiting,
    Running,
    Unpacking,
    Done,
    Failed(String),
}

type Then = Box<dyn FnOnce(&mut App, Result<Got, String>)>;

pub struct Download {
    id: u32,
    pub name: String,
    file: gb::File,
    config: bool,
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
    /// Bytes per second.
    pub speed: u64,
    wish: Arc<AtomicU8>,
    /// A thread is working on it.
    busy: bool,
    dir: PathBuf,
    /// Finished while Deadlock was running; added once it closes.
    ready: Option<Got>,
    then: Option<Then>,
}

impl Download {
    pub fn paused(&self) -> bool {
        self.wish.load(Ordering::Relaxed) == PAUSE && self.active()
    }

    pub fn held(&self) -> bool {
        self.ready.is_some()
    }

    pub fn active(&self) -> bool {
        !matches!(self.phase, Phase::Done | Phase::Failed(_))
    }

    pub fn can_pause(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Running) && !self.held()
    }
}

enum Outcome {
    Got(Got),
    Stopped,
    Failed(String),
}

fn work(data: &Path, dir: &Path, file: &gb::File, config: bool, wish: &AtomicU8, report: &Reporter, id: u32) -> Outcome {
    let path = dir.join(dmm::util::safe_name(&file.name));
    let _doing = dmm::crash::doing("downloading", Some(&file.name));
    if std::fs::create_dir_all(dir).is_err() {
        return Outcome::Failed("Couldn't create the download folder".into());
    }
    let mut last = String::new();
    let mut fetched = false;
    for n in 0..TRIES {
        if n > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        // GameBanana picks a mirror each time, so another try often helps.
        let (mut shown, mut mark) = (Instant::now(), None);
        let r = net::download(&file.url, &path, MAX_SIZE, &mut |done, total| {
            let (at, from) = *mark.get_or_insert((Instant::now(), done));
            if shown.elapsed().as_millis() >= 200 || done == total {
                shown = Instant::now();
                let speed = ((done - from) as f64 / at.elapsed().as_secs_f64().max(0.2)) as u64;
                report.then(move |a| {
                    if let Some(d) = a.download_mut(id) {
                        (d.done, d.total, d.speed) = (done, if total > 0 { total } else { d.total }, speed);
                    }
                });
            }
            wish.load(Ordering::Relaxed) == GO
        });
        match r {
            Ok(false) => return Outcome::Stopped,
            // Checked against GameBanana's own record before anything opens it.
            Ok(true) => match dmm::util::file_md5(&path) {
                Ok(sum) if sum == file.md5 => {
                    fetched = true;
                    break;
                }
                Ok(_) => last = "The download was corrupted; try again".into(),
                Err(e) => last = e,
            },
            // Trying again won't make the link safe.
            Err(e) if e.starts_with("Refused") => return Outcome::Failed(e),
            Err(e) => {
                last = e;
                continue;
            }
        }
        let _ = std::fs::remove_file(&path);
    }
    if !fetched {
        return Outcome::Failed(last);
    }
    if config {
        return Outcome::Got(Got::Config(path));
    }
    report.then(move |a| {
        if let Some(d) = a.download_mut(id) {
            d.phase = Phase::Unpacking;
        }
    });
    let staged = stage(data, &path);
    let _ = std::fs::remove_dir_all(dir);
    match staged {
        Ok(s) => Outcome::Got(Got::Mod(s)),
        Err(e) => Outcome::Failed(e),
    }
}

pub const NO_RAR: &str = "It's a RAR file, which isn't supported. Download it from GameBanana yourself, extract it and add the file inside";

impl App {
    fn download_mut(&mut self, id: u32) -> Option<&mut Download> {
        self.downloads.iter_mut().find(|d| d.id == id)
    }

    /// Queues a file. `then` runs once, with the unpacked mod or the reason
    /// there is none.
    pub fn download(&mut self, name: &str, file: gb::File, config: bool, then: impl FnOnce(&mut App, Result<Got, String>) + 'static) {
        let refuse = if file.flagged {
            Some("GameBanana's virus scan flagged this file")
        } else if file.md5.is_empty() {
            Some("GameBanana has no checksum for this file, so it can't be checked")
        } else if file.is_rar() {
            Some(NO_RAR)
        } else {
            None
        };
        if let Some(e) = refuse {
            return then(self, Err(e.into()));
        }
        self.next_download += 1;
        let dir = self.core.data.join("downloads").join(dmm::core::unique_id());
        self.downloads.push(Download { id: self.next_download, name: name.into(), total: file.size, file, config, phase: Phase::Waiting, done: 0, speed: 0, wish: Arc::new(AtomicU8::new(GO)), busy: false, dir, ready: None, then: Some(Box::new(then)) });
        self.pump();
    }

    /// Starts waiting downloads and hands over finished ones.
    pub fn pump(&mut self) {
        loop {
            let running = self.downloads.iter().filter(|d| d.busy).count();
            let next = self.downloads.iter().position(|d| d.phase == Phase::Waiting && !d.busy && !d.held() && !d.paused());
            let Some(i) = next.filter(|_| running < AT_ONCE) else { break };
            let d = &mut self.downloads[i];
            (d.phase, d.busy) = (Phase::Running, true);
            let (id, file, config, wish, dir) = (d.id, d.file.clone(), d.config, d.wish.clone(), d.dir.clone());
            let data = self.core.data.clone();
            self.job(move |report| work(&data, &dir, &file, config, &wish, report, id), move |a, out| a.downloaded(id, out));
        }
        if self.downloads.iter().any(Download::held) && !sys::game_running() {
            let ids: Vec<u32> = self.downloads.iter().filter(|d| d.held()).map(|d| d.id).collect();
            for id in ids {
                if let Some(got) = self.download_mut(id).and_then(|d| d.ready.take()) {
                    self.finish(id, Ok(got));
                }
            }
        }
        self.redraw();
    }

    fn downloaded(&mut self, id: u32, out: Outcome) {
        let Some(d) = self.download_mut(id) else { return };
        d.busy = false;
        d.speed = 0;
        if d.wish.load(Ordering::Relaxed) == CANCEL {
            drop(out);
            self.finish(id, Err(CANCELLED.into()));
        } else {
            match out {
                // Paused, or already resumed again; continues where it was.
                Outcome::Stopped => d.phase = Phase::Waiting,
                // Nothing may change now, but don't throw the download away.
                Outcome::Got(got) if sys::game_running() => {
                    d.phase = Phase::Waiting;
                    d.ready = Some(got);
                }
                Outcome::Got(got) => self.finish(id, Ok(got)),
                Outcome::Failed(e) => self.finish(id, Err(e)),
            }
        }
        self.pump();
    }

    fn finish(&mut self, id: u32, r: Result<Got, String>) {
        let Some(d) = self.download_mut(id) else { return };
        d.phase = match &r {
            Ok(_) => Phase::Done,
            Err(e) => Phase::Failed(e.clone()),
        };
        let (then, dir) = (d.then.take(), d.dir.clone());
        if r.is_err() {
            // Ours alone, and nothing uses it any more.
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(then) = then {
            then(self, r);
        }
    }

    pub fn pause_download(&mut self, n: usize) {
        if let Some(d) = self.downloads.get_mut(n).filter(|d| d.can_pause()) {
            let now = if d.paused() { GO } else { PAUSE };
            d.wish.store(now, Ordering::Relaxed);
        }
        self.pump();
    }

    pub fn cancel_download(&mut self, n: usize) {
        let Some(d) = self.downloads.get_mut(n).filter(|d| d.active()) else { return };
        d.wish.store(CANCEL, Ordering::Relaxed);
        if !d.busy {
            d.ready = None;
            let id = d.id;
            self.finish(id, Err(CANCELLED.into()));
        }
        self.pump();
    }

    pub fn active_downloads(&self) -> usize {
        self.downloads.iter().filter(|d| d.active()).count()
    }

    /// One line for the status bar while something downloads.
    pub fn download_line(&self) -> Option<String> {
        let moving: Vec<&Download> = self.downloads.iter().filter(|d| d.active() && !d.paused() && !d.held()).collect();
        let (done, total) = moving.iter().fold((0, 0), |s, d| (s.0 + d.done, s.1 + d.total.max(1)));
        let first = moving.first()?;
        let what = if moving.len() == 1 { first.name.clone() } else { format!("{} files", moving.len()) };
        Some(format!("Downloading {what}: {}%", (done * 100 / total).min(100)))
    }
}
