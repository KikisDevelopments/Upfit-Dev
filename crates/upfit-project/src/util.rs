//! Small helpers: scoped-thread parallel map, compact-pretty JSON.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Parallel map preserving order (std scoped threads, no rayon).
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(usize, &T) -> R + Sync) -> Vec<R> {
    let n = items.len();
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8).min(n.max(1));
    if workers <= 1 || n <= 1 {
        return items.iter().enumerate().map(|(i, t)| f(i, t)).collect();
    }
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<R>>> = Mutex::new((0..n).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let r = f(i, &items[i]);
                out.lock().unwrap()[i] = Some(r);
            });
        }
    });
    out.into_inner().unwrap().into_iter().map(|r| r.expect("worker filled slot")).collect()
}

/// Pretty JSON where arrays containing only scalars stay on one line
/// (matrices, props, colour tuples) - readable and git-diff friendly.
pub fn to_json_pretty_compact<T: serde::Serialize>(v: &T) -> serde_json::Result<Vec<u8>> {
    let pretty = serde_json::to_vec_pretty(v)?;
    Ok(collapse_scalar_arrays(&pretty))
}

fn collapse_scalar_arrays(s: &[u8]) -> Vec<u8> {
    // For each '[', find its matching ']' (string-aware). If no '{' or '['
    // occurs in between (outside strings), emit it with whitespace squeezed.
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    let mut in_str = false;
    while i < s.len() {
        let c = s[i];
        if in_str {
            out.push(c);
            if c == b'\\' {
                if let Some(&n) = s.get(i + 1) {
                    out.push(n);
                    i += 1;
                }
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => {
                in_str = true;
                out.push(c);
                i += 1;
            }
            b'[' => {
                if let Some(end) = scalar_array_end(s, i) {
                    // squeeze
                    let mut j = i;
                    let mut st = false;
                    let mut pending_space = false;
                    while j <= end {
                        let d = s[j];
                        if st {
                            out.push(d);
                            if d == b'\\' {
                                out.push(s[j + 1]);
                                j += 1;
                            } else if d == b'"' {
                                st = false;
                            }
                        } else if d == b' ' || d == b'\n' || d == b'\r' || d == b'\t' {
                            pending_space = true;
                        } else {
                            if pending_space && out.last() == Some(&b',') {
                                out.push(b' ');
                            }
                            pending_space = false;
                            if d == b'"' {
                                st = true;
                            }
                            out.push(d);
                        }
                        j += 1;
                    }
                    i = end + 1;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Index of the ']' matching the '[' at `start` if the array holds only
/// scalars, else None.
fn scalar_array_end(s: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    let mut in_str = false;
    while i < s.len() {
        let c = s[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'[' | b'{' => return None,
                b']' => return Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collapses_only_scalar_arrays() {
        let v = serde_json::json!({"m": [1.0, 2.5, -0.0], "p": [["a [x]", "b\"]"]], "o": [{"k": 1}], "e": []});
        let s = String::from_utf8(to_json_pretty_compact(&v).unwrap()).unwrap();
        assert!(s.contains("\"m\": [1.0, 2.5, -0.0]"), "{s}");
        assert!(s.contains("[\"a [x]\", \"b\\\"]\"]"), "{s}");
        let back: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back, v);
    }
    #[test]
    fn par_map_order() {
        let v: Vec<usize> = (0..100).collect();
        assert_eq!(par_map(&v, |_, x| x * 2), (0..100).map(|x| x * 2).collect::<Vec<_>>());
    }
}
