//! HTTPS through WinHTTP, which Windows already ships.
use super::sys::{from_wide, wide};
use dmm::{gamebanana as gb, lookup};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Networking::WinHttp::*;

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}
impl Handle {
    fn new(h: *mut core::ffi::c_void) -> Result<Handle, String> {
        if h.is_null() {
            Err(offline())
        } else {
            Ok(Handle(h))
        }
    }
}

fn offline() -> String {
    "Couldn't connect. Check your internet connection".into()
}

/// Download speed limit in KB per second, shared by all downloads. 0 is none.
pub static LIMIT: AtomicU32 = AtomicU32::new(0);

fn throttle(bytes: usize) {
    static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    let limit = LIMIT.load(Ordering::Relaxed);
    if limit == 0 {
        return;
    }
    let now = Instant::now();
    let until = {
        let mut next = NEXT.lock().unwrap();
        let start = next.map_or(now, |n| n.max(now));
        *next = Some(start + Duration::from_secs_f64(bytes as f64 / (limit as f64 * 1024.0)));
        start
    };
    std::thread::sleep(until - now);
}

fn local(url: &str) -> bool {
    url.starts_with("http://127.0.0.1:")
}

/// Downloads to a file, continuing one that is partly there. `progress(done,
/// total)` returns false to stop; then so does this.
pub fn download(url: &str, path: &Path, limit: u64, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<bool, String> {
    let bad = "Couldn't save the download";
    let mut file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(|_| bad)?;
    let have = file.seek(SeekFrom::End(0)).map_err(|_| bad)?;
    stream(url, have, &mut file, limit, &mut |n| throttle(n), progress)
}

trait Sink: Write {
    /// Start over: the server sends the whole file again.
    fn restart(&mut self) -> std::io::Result<()>;
}
impl Sink for std::fs::File {
    fn restart(&mut self) -> std::io::Result<()> {
        self.set_len(0)?;
        self.seek(SeekFrom::Start(0)).map(|_| ())
    }
}
impl Sink for Vec<u8> {
    fn restart(&mut self) -> std::io::Result<()> {
        self.clear();
        Ok(())
    }
}

/// An answer being read. The handles close in this order.
struct Reply {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    status: u32,
}

impl Reply {
    fn number(&self, what: u32) -> Option<u32> {
        let (mut value, mut size) = (0u32, 4u32);
        let ok = unsafe { WinHttpQueryHeaders(self.request.0, what | WINHTTP_QUERY_FLAG_NUMBER, null(), (&mut value as *mut u32).cast(), &mut size, null_mut()) };
        (ok != 0).then_some(value)
    }

    fn location(&self) -> Option<String> {
        let mut buf = [0u16; 4096];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let ok = unsafe { WinHttpQueryHeaders(self.request.0, WINHTTP_QUERY_LOCATION, null(), buf.as_mut_ptr().cast(), &mut size, null_mut()) };
        (ok != 0).then(|| from_wide(&buf))
    }
}

/// Asks one address, without following redirects.
fn ask(url: &str, have: u64, body: Option<&str>) -> Result<Reply, String> {
    let (secure, rest) = match url.split_once("://") {
        Some(("https", r)) if gb::trusted(url) || (body.is_some() && url == lookup::URL) => (true, r),
        // Plain http only for a test server on this computer.
        Some(("http", r)) if local(url) => (false, r),
        _ => return Err("Refused a link that leads away from GameBanana".into()),
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = match host.split_once(':') {
        Some((h, p)) => (h, p.parse().unwrap_or(443)),
        None => (host, if secure { 443 } else { 80 }),
    };
    unsafe {
        let proxy = std::env::var("DMM_PROXY").ok().map(wide);
        let (access, proxy_ptr) = match &proxy {
            Some(p) => (WINHTTP_ACCESS_TYPE_NAMED_PROXY, p.as_ptr()),
            None => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null()),
        };
        let session = Handle::new(WinHttpOpen(wide(concat!("dmm/", env!("CARGO_PKG_VERSION"))).as_ptr(), access, proxy_ptr, null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 30_000);
        let connection = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let request = Handle::new(WinHttpOpenRequest(connection.0, wide(if body.is_some() { "POST" } else { "GET" }).as_ptr(), wide(format!("/{path}")).as_ptr(), null(), null(), null(), flags))?;
        // The lookup's connection is closed after each answer, never shared.
        let off = WINHTTP_DISABLE_REDIRECTS | if body.is_some() { WINHTTP_DISABLE_KEEP_ALIVE } else { 0 };
        if WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&off as *const u32).cast(), 4) == 0 {
            return Err("Couldn't set up a safe connection".into());
        }
        let header = match body {
            Some(_) => wide("Content-Type: application/json"),
            None => wide(format!("Range: bytes={have}-")),
        };
        let (headers, len) = if have > 0 || body.is_some() { (header.as_ptr(), header.len() as u32 - 1) } else { (null(), 0) };
        let body = body.unwrap_or("").as_bytes();
        let data = if body.is_empty() { null() } else { body.as_ptr().cast() };
        if WinHttpSendRequest(request.0, headers, len, data, body.len() as u32, body.len() as u32, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(offline());
        }
        let mut reply = Reply { request, _connection: connection, _session: session, status: 0 };
        reply.status = reply.number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        Ok(reply)
    }
}

fn stream(url: &str, have: u64, out: &mut dyn Sink, limit: u64, wait: &mut dyn FnMut(usize), progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<bool, String> {
    let mut at = url.to_string();
    let mut reply = ask(&at, have, None)?;
    // Every stop on the way is checked before it is contacted.
    for _ in 0..6 {
        if !matches!(reply.status, 301 | 302 | 303 | 307 | 308) {
            break;
        }
        let next = reply.location().ok_or("The server sent a broken link")?;
        let next = if next.starts_with('/') && !next.starts_with("//") {
            let host = at.split('/').take(3).collect::<Vec<_>>().join("/");
            format!("{host}{next}")
        } else {
            next
        };
        reply = ask(&next, have, None)?;
        at = next;
    }
    unsafe {
        let (request, status) = (&reply.request, reply.status);
        let mut done = match status {
            206 if have > 0 => have,
            // All of it was there already.
            416 if have > 0 => return Ok(true),
            200 => {
                out.restart().map_err(|_| "Couldn't save the download")?;
                0
            }
            _ => return Err(format!("The server answered with error {status}")),
        };
        let total = reply.number(WINHTTP_QUERY_CONTENT_LENGTH).map_or(0, |n| n as u64 + done);
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut n = 0u32;
            if WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 {
                return Err("The download was interrupted".into());
            }
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > limit {
                return Err("The download is too large".into());
            }
            out.write_all(&buf[..n as usize]).map_err(|_| "Couldn't save the download (disk full?)")?;
            if !progress(done, total) {
                return Ok(false);
            }
            wait(n as usize);
        }
        if total > 0 && done < total {
            return Err("The download was interrupted".into());
        }
    }
    Ok(true)
}

pub fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    stream(url, 0, &mut out, limit, &mut |_| {}, &mut |_, _| true)?;
    Ok(out)
}

pub fn json(url: &str) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&get(url, 8 << 20)?).map_err(|_| "GameBanana sent an unreadable answer".into())
}

/// Sends a short question and reads the answer. Redirects aren't followed.
pub fn post(url: &str, body: &str) -> Result<serde_json::Value, String> {
    let reply = ask(url, 0, Some(body))?;
    if reply.status != 200 {
        return Err(format!("The server answered with error {}", reply.status));
    }
    let (mut out, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let mut n = 0u32;
        if unsafe { WinHttpReadData(reply.request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) } == 0 || out.len() > 1 << 20 {
            return Err("The answer was interrupted".into());
        }
        if n == 0 {
            return serde_json::from_slice(&out).map_err(|_| "The lookup sent an unreadable answer".into());
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
}
