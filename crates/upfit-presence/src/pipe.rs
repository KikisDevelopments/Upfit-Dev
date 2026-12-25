//! The local pipe (on macOS and Linux a socket), without ever waiting in a read.

#[cfg(not(any(windows, unix)))]
pub(crate) use other::Pipe;
#[cfg(unix)]
pub(crate) use unix::Pipe;
#[cfg(windows)]
pub(crate) use windows::Pipe;

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, RawHandle};
    use std::ptr;

    /// The other end may learn who we are, but not act in our name (`SECURITY_IDENTIFICATION`).
    const SECURITY_IDENTIFICATION: u32 = 1 << 16;

    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(pipe: RawHandle, buffer: *mut c_void, size: u32, read: *mut u32, available: *mut u32, left: *mut u32) -> i32;
    }

    #[derive(Debug)]
    pub(crate) struct Pipe(File);

    impl Pipe {
        /// Opens an existing pipe. Fails at once if it is missing or busy.
        pub(crate) fn open(path: &str) -> io::Result<Self> {
            OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(path).map(Self)
        }

        #[cfg(test)]
        pub(crate) fn from_file(file: File) -> Self {
            Self(file)
        }

        /// Whatever has arrived; empty if nothing has. An error means the other end is gone.
        pub(crate) fn read_available(&mut self) -> io::Result<Vec<u8>> {
            let mut available = 0;
            // SAFETY: the handle is open for as long as `self.0` lives; null buffers are allowed
            // with size 0, and `available` is a valid u32 for the length of the call.
            let ok = unsafe { PeekNamedPipe(self.0.as_raw_handle(), ptr::null_mut(), 0, ptr::null_mut(), &mut available, ptr::null_mut()) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            // Only what is already there, so this read cannot wait.
            let mut bytes = vec![0; available.min(64 * 1024) as usize];
            if !bytes.is_empty() {
                let read = self.0.read(&mut bytes)?;
                bytes.truncate(read);
            }
            Ok(bytes)
        }

        /// One write call for the whole frame.
        pub(crate) fn write(&mut self, frame: &[u8]) -> io::Result<()> {
            self.0.write_all(frame)
        }
    }
}

/// macOS and Linux: Discord listens on a Unix domain socket.
#[cfg(unix)]
mod unix {
    use std::io::{self, ErrorKind, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::thread;
    use std::time::{Duration, Instant};

    /// How long a write may wait for room. A frame is far smaller than the socket's buffer, so there is
    /// normally always room.
    const WRITE_PATIENCE: Duration = Duration::from_millis(200);

    #[derive(Debug)]
    pub(crate) struct Pipe(UnixStream);

    impl Pipe {
        /// Connects to an existing socket. `NotFound` if nobody listens there.
        pub(crate) fn open(path: &str) -> io::Result<Self> {
            let stream = UnixStream::connect(path).map_err(|error| match error.kind() {
                // Unlike a Windows pipe the file stays behind when Discord crashes: nobody answers then. A path that
                // is too long for a socket (`InvalidInput`) cannot have one either.
                ErrorKind::ConnectionRefused | ErrorKind::NotADirectory | ErrorKind::InvalidInput => ErrorKind::NotFound.into(),
                _ => error,
            })?;
            Self::from_stream(stream)
        }

        pub(crate) fn from_stream(stream: UnixStream) -> io::Result<Self> {
            stream.set_nonblocking(true)?;
            Ok(Self(stream))
        }

        /// Whatever has arrived; empty if nothing has. An error means the other end is gone.
        pub(crate) fn read_available(&mut self) -> io::Result<Vec<u8>> {
            let mut bytes = vec![0; 64 * 1024];
            match self.0.read(&mut bytes) {
                Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
                Ok(read) => {
                    bytes.truncate(read);
                    Ok(bytes)
                }
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(Vec::new()),
                Err(error) => Err(error),
            }
        }

        /// The whole frame, or an error: after half a frame the connection is of no use.
        pub(crate) fn write(&mut self, mut frame: &[u8]) -> io::Result<()> {
            let deadline = Instant::now() + WRITE_PATIENCE;
            while !frame.is_empty() {
                match self.0.write(frame) {
                    Ok(0) => return Err(ErrorKind::WriteZero.into()),
                    Ok(written) => frame = &frame[written..],
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod other {
    use std::io;

    #[derive(Debug)]
    pub(crate) struct Pipe;

    impl Pipe {
        pub(crate) fn open(_path: &str) -> io::Result<Self> {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub(crate) fn read_available(&mut self) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub(crate) fn write(&mut self, _frame: &[u8]) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }
}

/// Where Discord's ten pipes are: every path without the digit at the end, in the order to look.
///
/// Source: <https://docs.discord.com/developers/topics/rpc>, "IPC Path".
pub(crate) fn prefixes() -> Vec<String> {
    #[cfg(windows)]
    return vec![r"\\?\pipe\discord-ipc-".to_owned()];
    #[cfg(not(windows))]
    socket_prefixes(&|name| std::env::var(name).ok())
}

/// The documented order is `$XDG_RUNTIME_DIR`, `$TMPDIR`, `$TMP`, `$TEMP`, `/tmp`. Discord uses the first that is set for
/// *it*, which need not be the first that is set for us, so all are looked at.
///
/// The two subfolders are not in Discord's documentation: inside a Flatpak or Snap package the runtime folder that Discord
/// sees is a folder of its own, which is found there from the outside.
#[cfg(any(not(windows), test))]
fn socket_prefixes(env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let set = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].into_iter().filter_map(env).filter(|dir| !dir.is_empty());
    let mut prefixes = Vec::new();
    for dir in set.chain(["/tmp".to_owned()]) {
        let dir = dir.trim_end_matches('/');
        for inside in ["", "app/com.discordapp.Discord/", "snap.discord/"] {
            let prefix = format!("{dir}/{inside}discord-ipc-");
            if !prefixes.contains(&prefix) {
                prefixes.push(prefix);
            }
        }
    }
    prefixes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockets_are_looked_for_in_discords_order() {
        let env = |name: &str| match name {
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_owned()),
            "TMPDIR" => Some("/var/folders/ab/T/".to_owned()),
            "TMP" => Some(String::new()),
            "TEMP" => Some("/tmp/".to_owned()),
            _ => None,
        };
        let plain: Vec<_> = socket_prefixes(&env).into_iter().step_by(3).collect();
        assert_eq!(plain, ["/run/user/1000/discord-ipc-", "/var/folders/ab/T/discord-ipc-", "/tmp/discord-ipc-"]);
        assert_eq!(
            socket_prefixes(&|_| None),
            ["/tmp/discord-ipc-", "/tmp/app/com.discordapp.Discord/discord-ipc-", "/tmp/snap.discord/discord-ipc-"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_has_the_one_pipe_name() {
        assert_eq!(prefixes(), [r"\\?\pipe\discord-ipc-"]);
    }
}
