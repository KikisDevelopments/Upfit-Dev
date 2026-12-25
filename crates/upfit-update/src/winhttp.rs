//! One GET through WinHTTP, the HTTP and TLS client of Windows: certificates, proxy settings and security updates are those
//! of the system, and no TLS library has to be shipped.
//!
//! Redirects, cookies and logins are switched off in the request itself; `fetch.rs` decides about redirects.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, ERROR_WINHTTP_CLIENT_AUTH_CERT_NEEDED, ERROR_WINHTTP_SECURE_FAILURE,
    ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES,
    WINHTTP_DISABLE_KEEP_ALIVE, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_CONNECT_RETRIES, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, WINHTTP_OPTION_RECEIVE_TIMEOUT,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

use crate::fetch::{Get, Reply, Sink};
use crate::Failure;

/// Bytes per read.
const PIECE: usize = 16 * 1024;

/// A WinHTTP handle that is closed when dropped.
struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, Failure> {
        if raw.is_null() {
            Err(last_error())
        } else {
            Ok(Self(raw))
        }
    }

    fn set(&self, option: u32, value: u32) -> Result<(), Failure> {
        // SAFETY: the handle is open, and the buffer is one u32 of the length given.
        check(unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), size_of::<u32>() as u32) })
    }

    /// A header of the answer as text. `None` when it is missing or longer than `most` characters.
    fn header(&self, which: u32, most: usize) -> Option<String> {
        let mut text = vec![0_u16; most + 1];
        let mut bytes = u32::try_from(text.len() * 2).ok()?;
        // SAFETY: the buffer holds `bytes` bytes, and the call writes no more than that. Null name and index are allowed.
        let ok = unsafe { WinHttpQueryHeaders(self.0, which, null(), text.as_mut_ptr().cast(), &raw mut bytes, null_mut()) };
        if ok == 0 {
            return None;
        }
        String::from_utf16(text.get(..bytes as usize / 2)?).ok()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHTTP and is closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn check(ok: i32) -> Result<(), Failure> {
    if ok == 0 {
        Err(last_error())
    } else {
        Ok(())
    }
}

fn last_error() -> Failure {
    // SAFETY: no arguments, only reads a value of this thread.
    match unsafe { GetLastError() } {
        ERROR_WINHTTP_TIMEOUT => Failure::TimedOut,
        ERROR_WINHTTP_SECURE_FAILURE | ERROR_WINHTTP_CLIENT_AUTH_CERT_NEEDED => Failure::NotSecure,
        _ => Failure::NoConnection,
    }
}

pub(crate) fn send(get: &Get<'_>, sink: Sink<'_>) -> Result<Reply, Failure> {
    let url = get.url;
    // The tests talk to this PC and must not depend on its proxy settings.
    let proxy = if url.https { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY } else { WINHTTP_ACCESS_TYPE_NO_PROXY };
    let (agent, host, verb, path) = (wide(get.agent), wide(&url.host), wide("GET"), wide(&url.path));
    // SAFETY: `agent` is zero-terminated and outlives the call; null is allowed for the proxy names.
    let session = Handle::new(unsafe { WinHttpOpen(agent.as_ptr(), proxy, null(), null(), 0) })?;
    if url.https {
        const TLS_1_2: u32 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
        // Windows 10 does not know 1.3 here
        session
            .set(WINHTTP_OPTION_SECURE_PROTOCOLS, TLS_1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3)
            .or_else(|_| session.set(WINHTTP_OPTION_SECURE_PROTOCOLS, TLS_1_2))?;
    }
    session.set(WINHTTP_OPTION_CONNECT_RETRIES, 1)?;
    // SAFETY: the session is open and `host` is zero-terminated.
    let connection = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), url.port, 0) })?;
    let flags = if url.https { WINHTTP_FLAG_SECURE } else { 0 };
    // SAFETY: the connection is open, the texts are zero-terminated; null means HTTP/1.1, no referrer, no Accept header.
    let request = Handle::new(unsafe { WinHttpOpenRequest(connection.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), flags) })?;
    request.set(
        WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_KEEP_ALIVE,
    )?;

    // each step may take what is left of the whole time; 0 would mean "for ever", which `left` never gives
    let millis = |get: &Get<'_>| get.left().map(|left| i32::try_from(left.as_millis()).unwrap_or(i32::MAX));
    let left = millis(get)?;
    // SAFETY: the request is open.
    check(unsafe { WinHttpSetTimeouts(request.0, left, left, left, left) })?;
    // SAFETY: the request is open; there are no extra headers and no body.
    check(unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) })?;
    let left = millis(get)?.unsigned_abs();
    request.set(WINHTTP_OPTION_RECEIVE_TIMEOUT, left)?;
    request.set(WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, left)?;
    // SAFETY: the request was sent.
    check(unsafe { WinHttpReceiveResponse(request.0, null_mut()) })?;

    match request.header(WINHTTP_QUERY_STATUS_CODE, 8).and_then(|s| s.parse().ok()).ok_or(Failure::NoConnection)? {
        200 => {}
        301 | 302 | 303 | 307 | 308 => return request.header(WINHTTP_QUERY_LOCATION, 8 * 1024).map(Reply::Redirect).ok_or(Failure::Redirect),
        other => return Err(Failure::Status(other)),
    }
    // said to be too long: do not read any of it
    if request.header(WINHTTP_QUERY_CONTENT_LENGTH, 32).and_then(|s| s.parse::<u64>().ok()).is_some_and(|n| n > get.cap) {
        return Err(Failure::TooBig);
    }
    let mut piece = [0_u8; PIECE];
    let mut total = 0_u64;
    loop {
        // a server that sends a little now and then does not get more time
        request.set(WINHTTP_OPTION_RECEIVE_TIMEOUT, millis(get)?.unsigned_abs())?;
        let mut waiting = 0;
        // SAFETY: the answer has begun; `waiting` is a valid u32.
        check(unsafe { WinHttpQueryDataAvailable(request.0, &raw mut waiting) })?;
        if waiting == 0 {
            return Ok(Reply::Done);
        }
        let mut read = 0;
        // SAFETY: `piece` holds PIECE bytes and no more are asked for; `read` is a valid u32.
        check(unsafe { WinHttpReadData(request.0, piece.as_mut_ptr().cast(), waiting.min(PIECE as u32), &raw mut read) })?;
        let got = piece.get(..read as usize).ok_or(Failure::NoConnection)?;
        total += got.len() as u64;
        if total > get.cap {
            return Err(Failure::TooBig);
        }
        sink(got)?;
    }
}
