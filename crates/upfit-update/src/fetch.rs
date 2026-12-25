//! GET with the rules of this crate: https, few redirects to known hosts, a size limit, a time limit.

use std::time::{Duration, Instant};

use crate::url::Url;
use crate::{Failure, Source};

const MAX_REDIRECTS: usize = 5;

/// What one request brought.
pub(crate) enum Reply {
    /// The body went to the sink.
    Done,
    Redirect(String),
}

/// One request without following anything.
pub(crate) struct Get<'a> {
    pub url: &'a Url,
    pub agent: &'a str,
    /// Most bytes of the body.
    pub cap: u64,
    pub deadline: Instant,
}

/// Takes the body piece by piece.
pub(crate) type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), Failure>;

impl Get<'_> {
    /// The time that is left.
    pub fn left(&self) -> Result<Duration, Failure> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left < Duration::from_millis(1) {
            Err(Failure::TimedOut)
        } else {
            Ok(left)
        }
    }
}

pub(crate) fn agent(version: &semver::Version) -> String {
    format!("Upfit/{version}")
}

/// Follows redirects and gives the body to `sink`. More than `cap` bytes is an error, and they are not read.
pub(crate) fn stream(source: &Source, url: &Url, agent: &str, cap: u64, deadline: Instant, sink: Sink<'_>) -> Result<(), Failure> {
    let mut url = url.clone();
    for _ in 0..=MAX_REDIRECTS {
        let get = Get { url: &url, agent, cap, deadline };
        get.left()?;
        match send(&get, sink)? {
            Reply::Done => return Ok(()),
            Reply::Redirect(to) => url = url.redirect(&to, &source.redirect_hosts, source.loopback)?,
        }
    }
    Err(Failure::Redirect)
}

/// A small file.
pub(crate) fn small(source: &Source, name: &str, agent: &str, cap: usize, deadline: Instant) -> Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    stream(source, &source.base.file(name), agent, cap as u64, deadline, &mut |piece| {
        body.extend_from_slice(piece);
        Ok(())
    })?;
    Ok(body)
}

#[cfg(windows)]
fn send(get: &Get<'_>, sink: Sink<'_>) -> Result<Reply, Failure> {
    #[cfg(test)]
    if by_curl() {
        return crate::curl::send(get, sink);
    }
    crate::winhttp::send(get, sink)
}

#[cfg(not(windows))]
fn send(get: &Get<'_>, sink: Sink<'_>) -> Result<Reply, Failure> {
    crate::curl::send(get, sink)
}

/// Do the tests go through curl? On Windows with `UPFIT_TEST_CURL=1`, to try there what macOS and Linux use.
#[cfg(test)]
pub(crate) fn by_curl() -> bool {
    !cfg!(windows) || std::env::var_os("UPFIT_TEST_CURL").is_some()
}
