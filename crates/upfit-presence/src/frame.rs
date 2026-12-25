//! Frames on Discord's local pipe: a little-endian `u32` opcode, a little-endian `u32` length, then
//! that many bytes of JSON.

pub(crate) const HANDSHAKE: u32 = 0;
pub(crate) const FRAME: u32 = 1;
pub(crate) const CLOSE: u32 = 2;
pub(crate) const PING: u32 = 3;
pub(crate) const PONG: u32 = 4;

const HEADER: usize = 8;
/// Discord's answers are a few kB. Anything near this is not Discord.
pub(crate) const MAX_PAYLOAD: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub opcode: u32,
    pub payload: Vec<u8>,
}

/// One buffer for the whole frame: Discord wants header and payload in a single write.
pub(crate) fn encode(opcode: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// The announced length is beyond [`MAX_PAYLOAD`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TooLong;

/// Puts frames back together from whatever pieces the pipe delivers.
#[derive(Default)]
pub(crate) struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next complete frame, if there is one.
    pub(crate) fn next_frame(&mut self) -> Result<Option<Frame>, TooLong> {
        let Some((opcode, rest)) = self.buffer.split_first_chunk::<4>() else { return Ok(None) };
        let Some((length, rest)) = rest.split_first_chunk::<4>() else { return Ok(None) };
        let opcode = u32::from_le_bytes(*opcode);
        let length = u32::from_le_bytes(*length) as usize;
        if length > MAX_PAYLOAD {
            return Err(TooLong);
        }
        let Some(payload) = rest.get(..length) else { return Ok(None) };
        let frame = Frame { opcode, payload: payload.to_vec() };
        self.buffer.drain(..HEADER + length);
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_opcode_and_length_little_endian() {
        assert_eq!(encode(FRAME, b"{}"), [1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']);
        let long = encode(HANDSHAKE, &[b'x'; 0x0102]);
        assert_eq!(long[..8], [0, 0, 0, 0, 0x02, 0x01, 0, 0]);
    }

    #[test]
    fn decodes_byte_by_byte() {
        let bytes = encode(PING, b"{\"a\":1}");
        let mut decoder = Decoder::default();
        for byte in &bytes[..bytes.len() - 1] {
            decoder.push(&[*byte]);
            assert_eq!(decoder.next_frame(), Ok(None));
        }
        decoder.push(&bytes[bytes.len() - 1..]);
        assert_eq!(decoder.next_frame(), Ok(Some(Frame { opcode: PING, payload: b"{\"a\":1}".to_vec() })));
        assert_eq!(decoder.next_frame(), Ok(None));
    }

    #[test]
    fn decodes_two_frames_from_one_read() {
        let mut decoder = Decoder::default();
        decoder.push(&[encode(FRAME, b"one"), encode(CLOSE, b"")].concat());
        assert_eq!(decoder.next_frame(), Ok(Some(Frame { opcode: FRAME, payload: b"one".to_vec() })));
        assert_eq!(decoder.next_frame(), Ok(Some(Frame { opcode: CLOSE, payload: Vec::new() })));
        assert_eq!(decoder.next_frame(), Ok(None));
    }

    #[test]
    fn refuses_an_absurd_length_before_reading_it() {
        let mut decoder = Decoder::default();
        decoder.push(&[1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(decoder.next_frame(), Err(TooLong));
    }
}
