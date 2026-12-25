//! Bounds-checked little-endian primitives (port of z3d.py `u32` / `rstr`).

use crate::Z3dError;

pub(crate) type R<T> = Result<T, Z3dError>;

#[inline]
pub(crate) fn u32_at(b: &[u8], o: usize) -> R<u32> {
    match b.get(o..o.wrapping_add(4)) {
        Some(s) if o.checked_add(4).is_some() => Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]])),
        _ => Err(Z3dError::Truncated(o)),
    }
}

#[inline]
pub(crate) fn f32_at(b: &[u8], o: usize) -> R<f32> {
    u32_at(b, o).map(f32::from_bits)
}

pub(crate) fn u32s<const N: usize>(b: &[u8], o: usize) -> R<[u32; N]> {
    let mut a = [0u32; N];
    for (i, x) in a.iter_mut().enumerate() {
        *x = u32_at(b, o + 4 * i)?;
    }
    Ok(a)
}

pub(crate) fn f32s<const N: usize>(b: &[u8], o: usize) -> R<[f32; N]> {
    let mut a = [0f32; N];
    for (i, x) in a.iter_mut().enumerate() {
        *x = f32_at(b, o + 4 * i)?;
    }
    Ok(a)
}

pub(crate) fn slice(b: &[u8], o: usize, n: usize) -> R<&[u8]> {
    o.checked_add(n).and_then(|e| b.get(o..e)).ok_or(Z3dError::Truncated(o))
}

/// Latin-1 decode (every byte maps to U+00XX), like Python `decode("latin1")`.
pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Latin-1 encode; chars > U+00FF become '?'.
pub fn latin1_bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect()
}

/// u32 length (incl. trailing NUL) + bytes; trailing NULs stripped.
/// Returns (string, offset after).
pub(crate) fn rstr(b: &[u8], o: usize) -> R<(String, usize)> {
    let n = u32_at(b, o)? as usize;
    if n > b.len().saturating_sub(o + 4) {
        return Err(Z3dError::Format(format!("string length {n} out of range at {o:#x}")));
    }
    let mut s = &b[o + 4..o + 4 + n];
    while let [rest @ .., 0] = s {
        s = rest;
    }
    Ok((latin1(s), o + 4 + n))
}

/// Lower-case hex, like Python `bytes.hex()`.
pub fn hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

pub(crate) fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
