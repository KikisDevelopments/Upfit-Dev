//! Reads at a position, from a file or from memory.

use std::fmt;
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom};
use std::sync::{Mutex, PoisonError};

use upfit_limits::read_up_to;

use crate::Result;

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

pub struct Source {
    reader: Mutex<Box<dyn ReadSeek>>,
    pub len: u64,
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Source({} bytes)", self.len)
    }
}

impl Source {
    pub fn new(mut reader: impl Read + Seek + Send + 'static) -> Result<Source> {
        let len = reader.seek(SeekFrom::End(0))?;
        Ok(Source { reader: Mutex::new(Box::new(reader)), len })
    }

    /// Exactly `len` bytes from `at`. The range is checked against the real size before the buffer is allocated.
    pub fn read(&self, at: u64, len: u64) -> Result<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new()); // an empty file may name any position
        }
        let short = || Error::new(ErrorKind::UnexpectedEof, "the archive ends too early");
        if at.checked_add(len).is_none_or(|end| end > self.len) {
            return Err(short().into());
        }
        let len = usize::try_from(len).map_err(|_| short())?;
        let mut reader = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        reader.seek(SeekFrom::Start(at))?;
        let data = read_up_to("archive", &mut *reader, len)??;
        if data.len() != len {
            return Err(short().into()); // the file shrank after it was opened
        }
        Ok(data)
    }
}
