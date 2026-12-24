//! Fast path for sample lines, working directly on the reader's buffer.
//!
//! Everything here returns `None` when the input isn't plain `[-]digits[.digits]` or the
//! result might not be correctly rounded; callers then use the standard library parser.

const POW10: [f64; 20] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19,
];

/// Accumulates decimal digits starting at `pos`, returning the position after the last one.
#[inline(always)]
fn digits(buf: &[u8], mut pos: usize, mantissa: &mut u64) -> usize {
    while let Some(c) = buf.get(pos) {
        let digit = c.wrapping_sub(b'0');
        if digit > 9 {
            break;
        }
        *mantissa = mantissa.wrapping_mul(10).wrapping_add(digit as u64);
        pos += 1;
    }
    pos
}

/// Parses a number at `pos`, returning it with the position after it.
/// The value is always identical to what `str::parse::<f32>` returns.
#[inline(always)]
fn number(buf: &[u8], pos: usize) -> Option<(f32, usize)> {
    let negative = *buf.get(pos)? == b'-';
    let start = pos + negative as usize;
    let mut mantissa = 0;
    let mut end = digits(buf, start, &mut mantissa);
    let mut count = end - start;
    let mut fraction = 0;
    if buf.get(end) == Some(&b'.') {
        let point = end + 1;
        end = digits(buf, point, &mut mantissa);
        fraction = end - point;
        count += fraction;
    }
    // 19 digits always fit in u64; up to 2^53 the mantissa is exact in f64, as is POW10,
    // so the division below is correctly rounded.
    if count == 0 || count > 19 || mantissa > 1 << 53 {
        return None;
    }
    let value = mantissa as f64 / POW10[fraction];
    // Rounding again to f32 can only go wrong when the f64 is exactly halfway between two f32s.
    if value.to_bits() & 0x1fff_ffff == 0x1000_0000 {
        return None;
    }
    let value = value as f32;
    Some((if negative { -value } else { value }, end))
}

#[inline(always)]
fn skip_blanks(buf: &[u8], mut pos: usize) -> usize {
    while matches!(buf.get(pos), Some(b' ' | b'\t')) {
        pos += 1;
    }
    pos
}

/// Parses one complete `r g b` line at `pos`, returning it with the start of the next line.
#[inline(always)]
pub(crate) fn line(buf: &[u8], pos: usize) -> Option<([f32; 3], usize)> {
    let (r, end) = number(buf, skip_blanks(buf, pos))?;
    let start = skip_blanks(buf, end);
    if start == end {
        return None;
    }
    let (g, end) = number(buf, start)?;
    let start = skip_blanks(buf, end);
    if start == end {
        return None;
    }
    let (b, end) = number(buf, start)?;
    let mut end = skip_blanks(buf, end);
    if buf.get(end) == Some(&b'\r') {
        end += 1;
    }
    (buf.get(end) == Some(&b'\n')).then_some(([r, g, b], end + 1))
}

#[cfg(test)]
mod tests {
    use super::{line, number};

    #[test]
    fn numbers_match_std() {
        let check = |s: &str| {
            if let Some((value, end)) = number(s.as_bytes(), 0) {
                assert_eq!(end, s.len(), "{s}");
                assert_eq!(value.to_bits(), s.parse::<f32>().unwrap().to_bits(), "{s}");
                return true;
            }
            false
        };
        for s in ["0", "-0.0", "1.", ".5", "-1.25", "0.0000000001", "65504.0"] {
            assert!(check(s), "{s} should use the fast path");
        }
        // f32 midpoint, too many digits, and syntax left to the standard parser
        for s in [
            "16777217",
            "0.12345678901234567890",
            "1e-5",
            "+1",
            "nan",
            "-",
            ".",
            "",
        ] {
            let fast = number(s.as_bytes(), 0);
            assert!(fast.is_none_or(|(_, end)| end < s.len()), "{s}");
        }
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in 0..300_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let places = i % 16;
            let fraction = state % 10u64.pow(places as u32);
            let whole = (state >> 56) % 3;
            check(&format!("{whole}.{fraction:0places$}"));
            check(&format!("-{whole}.{fraction:0places$}"));
            // exact and nearly exact f32 midpoints
            let value = f32::from_bits(0x3f00_0000 | (state >> 41) as u32);
            let midpoint = value as f64 + value.next_up() as f64;
            check(&format!("{:.places$}", midpoint / 2.0));
        }
    }

    #[test]
    fn lines_need_three_numbers_and_a_newline() {
        let expected = [0.0, 0.5, 1.0];
        for s in ["0 0.5 1\n", "0\t0.5\t1\r\n", "  0 \t0.5  1 \t\r\n"] {
            assert_eq!(line(s.as_bytes(), 0), Some((expected, s.len())), "{s:?}");
        }
        for s in [
            "",
            "0 0.5 1",
            "0 0.5\n",
            "0 0.5 1 2\n",
            "0 0.5 1e0\n",
            "# 0 0 0\n",
            "0-1 1\n",
        ] {
            assert_eq!(line(s.as_bytes(), 0), None, "{s:?}");
        }
    }
}
