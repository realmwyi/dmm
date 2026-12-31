//! HTTPS through WinHTTP, which Windows already ships.
use super::sys::wide;
use std::io::Write;
use std::ptr::{null, null_mut};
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

/// Streams `url` into `out`, calling `progress(done, total)`.
pub fn fetch(url: &str, out: &mut dyn Write, limit: u64, progress: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let (secure, rest) = match url.split_once("://") {
        Some(("https", r)) => (true, r),
        // Plain http only for a test server on this computer.
        Some(("http", r)) if r.starts_with("127.0.0.1") => (false, r),
        _ => return Err("Refused a link that isn't HTTPS".into()),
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
        let request = Handle::new(WinHttpOpenRequest(connection.0, wide("GET").as_ptr(), wide(format!("/{path}")).as_ptr(), null(), null(), null(), flags))?;
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(offline());
        }
        let number = |what: u32| {
            let mut value = 0u32;
            let mut size = 4u32;
            let ok = WinHttpQueryHeaders(request.0, what | WINHTTP_QUERY_FLAG_NUMBER, null(), (&mut value as *mut u32).cast(), &mut size, null_mut());
            (ok != 0).then_some(value)
        };
        let status = number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        if status != 200 {
            return Err(format!("The server answered with error {status}"));
        }
        let total = number(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as u64;
        let mut done = 0u64;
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
            progress(done, total);
        }
        if total > 0 && done < total {
            return Err("The download was interrupted".into());
        }
    }
    Ok(())
}

pub fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    fetch(url, &mut out, limit, &mut |_, _| {})?;
    Ok(out)
}

pub fn json(url: &str) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&get(url, 8 << 20)?).map_err(|_| "GameBanana sent an unreadable answer".into())
}
