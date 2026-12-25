//! The local pipe, without ever waiting in a read.

#[cfg(not(windows))]
pub(crate) use other::Pipe;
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

/// Not supported yet. On macOS and Linux Discord listens on a Unix socket `discord-ipc-{n}` in the
/// first of `$XDG_RUNTIME_DIR`, `$TMPDIR`, `$TMP`, `$TEMP`, `/tmp`: a non-blocking `UnixStream`
/// here, that path prefix in `worker.rs` and the `cfg!(windows)` in `config.rs` are what a port needs.
#[cfg(not(windows))]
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
