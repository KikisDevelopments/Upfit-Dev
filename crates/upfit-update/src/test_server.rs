//! A web server on this PC with the two files, a log of what it was asked, and bad manners on request.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;

use crate::{Channel, Source, Version, MANIFEST};

/// Throwaway keys, only for the tests.
pub const KEY: u8 = 7;
pub const OTHER_KEY: u8 = 8;

const PAGES: &str = "https://updates.example/releases/";

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub status: u32,
    pub body: Vec<u8>,
    headers: String,
    manner: Manner,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Manner {
    #[default]
    Good,
    Silent,
    Drip,
    DripHeaders,
    Endless,
}

impl Answer {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self { status: 200, body: body.into(), ..Self::default() }
    }

    pub fn status(status: u32) -> Self {
        Self { status, ..Self::default() }
    }

    pub fn with_status(self, status: u32) -> Self {
        Self { status, ..self }
    }

    pub fn silent() -> Self {
        Self { manner: Manner::Silent, ..Self::ok("") }
    }

    pub fn endless() -> Self {
        Self { manner: Manner::Endless, ..Self::ok("") }
    }

    pub fn drip(self) -> Self {
        Self { manner: Manner::Drip, ..self }
    }

    pub fn drip_headers(self) -> Self {
        Self { manner: Manner::DripHeaders, ..self }
    }

    pub fn header(mut self, line: &str) -> Self {
        self.headers.push_str(line);
        self.headers.push_str("\r\n");
        self
    }
}

pub fn sign(bytes: &[u8], key: u8) -> String {
    SigningKey::from_bytes(&[key; 32]).sign(bytes).to_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// A manifest with these versions, and its signature.
pub fn signed(versions: &[&str]) -> [Answer; 2] {
    let release = |v: &&str| {
        let channel = Channel::of(&Version::parse(v).unwrap());
        json!({ "version": v, "channel": channel, "page": format!("{PAGES}tag/v{v}"), "notes": "New things.", "from": "0.1.0-beta.1", "assets": [] })
    };
    let text = json!({ "format": 1, "issued": "2027-01-05T18:00:00Z", "releases": versions.iter().map(release).collect::<Vec<_>>() }).to_string();
    let signature = sign(text.as_bytes(), KEY);
    [Answer::ok(text), Answer::ok(signature)]
}

pub fn source(server: &Server) -> Source {
    let base = format!("http://127.0.0.1:{}/feed/", server.port);
    let key = SigningKey::from_bytes(&[KEY; 32]).verifying_key().to_bytes();
    let source = Source::build(&base, PAGES, &[], vec![key], true).unwrap();
    #[cfg(feature = "self-install")]
    let source = Source { download_base: format!("http://127.0.0.1:{}/download/", server.port), ..source };
    source
}

/// A new empty folder.
pub fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let name = format!("upfit-update-{}-{time}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[derive(Default)]
struct Shared {
    /// Manifest and signature. Any path that does not end in the manifest's name gives the second.
    answers: Mutex<Vec<Answer>>,
    requests: Mutex<Vec<String>>,
    hops: AtomicUsize,
    sent: AtomicU64,
    busy: AtomicUsize,
    stop: AtomicBool,
}

pub struct Server {
    pub port: u16,
    host: String,
    shared: Arc<Shared>,
}

impl Server {
    pub fn start(answers: [Answer; 2]) -> Self {
        Self::start_on("127.0.0.1", answers)
    }

    pub fn start_on(host: &str, answers: [Answer; 2]) -> Self {
        let listener = TcpListener::bind((host, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Shared { answers: Mutex::new(answers.into()), ..Shared::default() });
        let all = Arc::clone(&shared);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if all.stop.load(Ordering::SeqCst) {
                    return;
                }
                let one = Arc::clone(&all);
                one.busy.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let _ = one.serve(stream);
                    one.busy.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Self { port, host: host.to_owned(), shared }
    }

    /// Other files from now on.
    pub fn now(&self, answers: [Answer; 2]) {
        *self.shared.answers.lock().unwrap() = answers.into();
    }

    /// The manifest comes only after this many redirects.
    pub fn hops(&self, n: usize) {
        self.shared.hops.store(n, Ordering::SeqCst);
    }

    /// Everything that was asked, as it came in.
    pub fn requests(&self) -> Vec<String> {
        self.shared.requests.lock().unwrap().clone()
    }

    /// Bytes of endless answers that the other side took.
    pub fn sent(&self) -> u64 {
        self.shared.sent.load(Ordering::SeqCst)
    }

    /// Waits until all answers have ended.
    pub fn finish_writing(&self) {
        for _ in 0..500 {
            if self.shared.busy.load(Ordering::SeqCst) == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the client still reads");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect((self.host.as_str(), self.port));
    }
}

impl Shared {
    fn serve(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte)?;
            request.push(byte[0]);
        }
        let request = String::from_utf8_lossy(&request).into_owned();
        let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
        self.requests.lock().unwrap().push(request);

        // /feed/upfit-update.json, /1/upfit-update.json, /2/... until there were enough
        let hop = path.split('/').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
        if path.ends_with(MANIFEST) && hop < self.hops.load(Ordering::SeqCst) {
            write!(stream, "HTTP/1.1 302 X\r\nLocation: /{}/{MANIFEST}\r\nContent-Length: 0\r\n\r\n", hop + 1)?;
            return stream.shutdown(Shutdown::Write);
        }

        let answer = self.answers.lock().unwrap()[usize::from(!path.ends_with(MANIFEST))].clone();
        let length = if answer.manner == Manner::Endless || answer.headers.contains("Content-Length") {
            String::new()
        } else {
            format!("Content-Length: {}\r\n", answer.body.len())
        };
        let head = format!("HTTP/1.1 {} X\r\n{length}{}\r\n", answer.status, answer.headers);
        let pause = Duration::from_millis(100);
        match answer.manner {
            Manner::Good => {
                stream.write_all(head.as_bytes())?;
                stream.write_all(&answer.body)?;
                // the client closes; an answer shorter than announced leaves it waiting
                let _ = stream.read(&mut byte);
            }
            Manner::Silent => drop(stream.read(&mut byte)),
            Manner::DripHeaders | Manner::Drip => {
                if answer.manner == Manner::Drip {
                    stream.write_all(head.as_bytes())?;
                } else {
                    for b in head.as_bytes() {
                        stream.write_all(&[*b])?;
                        std::thread::sleep(pause);
                    }
                }
                for b in &answer.body {
                    stream.write_all(&[*b])?;
                    std::thread::sleep(pause);
                }
            }
            Manner::Endless => {
                stream.write_all(head.as_bytes())?;
                loop {
                    stream.write_all(&[b'x'; 4096])?;
                    self.sent.fetch_add(4096, Ordering::SeqCst);
                }
            }
        }
        Ok(())
    }
}
