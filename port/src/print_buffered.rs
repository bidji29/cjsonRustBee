//! The leaf `print_buffered`: `cJSON_PrintBuffered` with all it calls. A tree of items is printed into a block of
//! `prebuffer` bytes; each time `ensure` counts more than the block holds, the original takes a block of twice that
//! count, and it returns the last one. Only the sizes of those blocks and the text are seen from outside, so this
//! leaf keeps the block's length as a number, makes the original's calls to `ensure` with the same offsets, and
//! writes the text at the start of the answer's buffer. A byte that would fall past that buffer is dropped: a text
//! that long is refused at the end. The text's end is counted, not searched for, so no zero byte is ever written.
//! The list of blocks is put before the text at the end. The tree's form is read while printing, and the open arrays
//! and objects are kept in a table rather than on the stack: the original refuses over 1000.
//! The printing of values is that of the accepted leaf print_value, and its numbers are those of print_number: the
//! C library converts exactly both ways ("%1.15g", "%lg", "%1.17g"), and so does this, on big integers.

const LIMBS: usize = 96;

/// An unsigned big integer, 32-bit limbs, the low one first: wide enough for every value used here (the largest
/// is a 53-bit significand times 5^1074, under 2^2548).
type Big = [u32; LIMBS];

fn big(v: u64) -> Big {
    let mut w = [0u32; LIMBS];
    (w[0], w[1]) = (v as u32, (v >> 32) as u32);
    w
}

fn is_zero(a: &Big) -> bool { a.iter().all(|&x| x == 0) }

fn bit_len(a: &Big) -> usize {
    (0..LIMBS).rev().find(|&i| a[i] != 0).map_or(0, |i| i * 32 + 32 - a[i].leading_zeros() as usize)
}

/// a *= base^k, base being 2, 5 or 10.
fn mul_pow(a: &mut Big, base: u32, k: u32) {
    let chunk = match base { 2 => 31, 5 => 13, _ => 9 };
    let mut left = k;
    while left > 0 {
        let step = left.min(chunk);
        let (f, mut carry) = (base.pow(step) as u64, 0u64);
        for x in a.iter_mut() {
            let t = *x as u64 * f + carry;
            (*x, carry) = (t as u32, t >> 32);
        }
        left -= step;
    }
}

/// a /= d, and the remainder.
fn div_small(a: &mut Big, d: u64) -> u32 {
    let mut rem = 0u64;
    for x in a.iter_mut().rev() {
        let cur = (rem << 32) | *x as u64;
        (*x, rem) = ((cur / d) as u32, cur % d);
    }
    rem as u32
}

/// When a >= o: a -= o, and true.
fn sub_if_ge(a: &mut Big, o: &Big) -> bool {
    let (mut t, mut borrow) = (*a, false);
    for i in 0..LIMBS {
        let (x, b1) = t[i].overflowing_sub(o[i]);
        let (y, b2) = x.overflowing_sub(borrow as u32);
        (t[i], borrow) = (y, b1 || b2);
    }
    if !borrow { *a = t; }
    !borrow
}

fn push(out: &mut [u8], n: &mut usize, text: &[u8]) {
    out[*n..*n + text.len()].copy_from_slice(text);
    *n += text.len();
}

/// The exact decimal digits of a finite, nonzero, positive double (its bits): the count of digits written at the
/// start of `digits`, and the decimal exponent of the first one.
fn decimal(bits: u64, digits: &mut [u8; 800]) -> (usize, i32) {
    let (frac, ex) = (bits & ((1u64 << 52) - 1), ((bits >> 52) & 0x7ff) as i32);
    let (m, e) = if ex == 0 { (frac, -1074) } else { (frac | (1u64 << 52), ex - 1075) };
    let mut n = big(m);
    // m * 2^e = m * 5^-e / 10^-e
    if e >= 0 { mul_pow(&mut n, 2, e as u32) } else { mul_pow(&mut n, 5, (-e) as u32) }
    let mut at = 800; // the digits, nine at a time from the last, written at the end (767 at most), then moved
    while !is_zero(&n) {
        let mut x = div_small(&mut n, 1_000_000_000);
        for _ in 0..9 {
            at -= 1;
            digits[at] = b'0' + (x % 10) as u8;
            x /= 10;
        }
    }
    while digits[at] == b'0' { at += 1; }
    digits.copy_within(at.., 0);
    (800 - at, (800 - at) as i32 - 1 + e.min(0))
}

/// The exact digits rounded to p significant digits (to the nearest, the even digit in a tie), and the decimal
/// exponent of the first digit after rounding.
fn round_to(digits: &[u8; 800], nd: usize, x0: i32, p: usize) -> ([u8; 17], i32) {
    let mut r = [b'0'; 17];
    let have = nd.min(p);
    r[..have].copy_from_slice(&digits[..have]);
    if nd <= p { return (r, x0); }
    let (next, odd) = (digits[p], (r[p - 1] - b'0') % 2 == 1);
    if next < b'5' || (next == b'5' && !odd && digits[p + 1..nd].iter().all(|&ch| ch == b'0')) {
        return (r, x0);
    }
    for i in (0..p).rev() {
        if r[i] != b'9' {
            r[i] += 1;
            return (r, x0);
        }
        r[i] = b'0';
    }
    r[0] = b'1'; // all nines: 10...0, one place higher
    (r, x0 + 1)
}

/// What "%1.<p>g" writes for the rounded digits r (p of them) and decimal exponent x.
fn format_g(neg: bool, r: &[u8; 17], p: usize, x: i32, out: &mut [u8]) -> usize {
    let mut n = 0;
    push(out, &mut n, if neg { b"-" } else { b"" });
    let mut last = p;
    while last > 0 && r[last - 1] == b'0' { last -= 1; }
    // the digits before the point, when the text has no exponent: "0.000…" stands before them all
    let ip = if x < -4 || x >= p as i32 { 1 } else if x < 0 { 0 } else { x as usize + 1 };
    if ip == 0 { push(out, &mut n, &b"0.000"[..(1 - x) as usize]); }
    push(out, &mut n, &r[..ip]);
    if last > ip {
        push(out, &mut n, if ip == 0 { b"" } else { b"." });
        push(out, &mut n, &r[ip..last]);
    }
    if x < -4 || x >= p as i32 {
        push(out, &mut n, if x < 0 { b"e-" } else { b"e+" });
        let a = x.unsigned_abs();
        if a >= 100 { push(out, &mut n, &[b'0' + (a / 100) as u8]); }
        push(out, &mut n, &[b'0' + (a / 10 % 10) as u8, b'0' + (a % 10) as u8]);
    }
    n
}

/// The double nearest to dm * 10^q (the even one in a tie; infinity past the largest), as strtod reads it.
fn nearest(dm: u64, q: i32) -> f64 {
    if dm == 0 { return 0.0; }
    let (mut num, mut den) = (big(dm), big(1));
    if q >= 0 { mul_pow(&mut num, 10, q as u32) } else { mul_pow(&mut den, 10, (-q) as u32) }
    let sh: i64 = 64 - (bit_len(&num) as i64 - bit_len(&den) as i64);
    if sh >= 0 { mul_pow(&mut num, 2, sh as u32) } else { mul_pow(&mut den, 2, (-sh) as u32) }
    // num / den now lies in [2^63, 2^65): its integer part, bit by bit, from the bit 65.
    mul_pow(&mut den, 2, 65);
    let mut quo: u128 = 0;
    for _ in 0..66 {
        quo = quo << 1 | sub_if_ge(&mut num, &den) as u128;
        mul_pow(&mut num, 2, 1);
    }
    let sticky = !is_zero(&num);
    // The value is (quo + a fraction, nonzero when sticky) * 2^-sh.
    let l = 128 - quo.leading_zeros() as i64;
    let mut e = l - 1 - sh;
    let drop: i64 = if e >= -1022 { l - 53 } else { sh - 1074 };
    if drop >= 128 { return 0.0; }
    let drop = drop as u32;
    let (kept, rem, half) = (quo >> drop, quo & ((1u128 << drop) - 1), 1u128 << (drop - 1));
    let mut kept = kept + (rem > half || (rem == half && (sticky || kept & 1 == 1))) as u128;
    // a subnormal; rounded up to 2^52, it is the smallest normal, whose bits these are too
    if e < -1022 { return f64::from_bits(kept as u64); }
    if kept == 1u128 << 53 {
        kept >>= 1;
        e += 1;
    }
    if e > 1023 { return f64::INFINITY; }
    f64::from_bits((((e + 1023) as u64) << 52) | (kept as u64 - (1u64 << 52)))
}

fn fabs(x: f64) -> f64 { f64::from_bits(x.to_bits() & !(1u64 << 63)) }

fn compare_double(a: f64, b: f64) -> bool {
    let max_val = if fabs(a) > fabs(b) { fabs(a) } else { fabs(b) };
    fabs(a - b) <= max_val * f64::EPSILON
}

/// The text `print_number` writes for an item's valuedouble (its bits) and valueint: its length.
fn number_text(bits: u64, vi: i32, out: &mut [u8; 26]) -> usize {
    let (d, mut n) = (f64::from_bits(bits), 0);
    let (neg, mag) = (bits >> 63 == 1, bits & !(1u64 << 63));
    if d.is_nan() || d.is_infinite() {
        push(out, &mut n, b"null");
    } else if d == vi as f64 {
        // "%d"
        push(out, &mut n, if vi < 0 { b"-" } else { b"" });
        let (mut v, mut tmp, mut t) = (vi.unsigned_abs(), [0u8; 10], 10);
        while t == 10 || v > 0 {
            t -= 1;
            tmp[t] = b'0' + (v % 10) as u8;
            v /= 10;
        }
        push(out, &mut n, &tmp[t..]);
    } else if mag == 0 {
        // a zero whose valueint is not 0: "%1.15g" writes it, and it reads back equal
        push(out, &mut n, if neg { b"-0" } else { b"0" });
    } else {
        let mut digits = [0u8; 800];
        let (nd, x0) = decimal(mag, &mut digits);
        let (r15, x15) = round_to(&digits, nd, x0, 15);
        let dm = r15[..15].iter().fold(0u64, |dm, &ch| dm * 10 + (ch - b'0') as u64);
        let t = nearest(dm, x15 - 14);
        if compare_double(if neg { -t } else { t }, d) { return format_g(neg, &r15, 15, x15, out); }
        let (r17, x17) = round_to(&digits, nd, x0, 17);
        return format_g(neg, &r17, 17, x17, out);
    }
    n
}

const NESTING_LIMIT: usize = 1000;
/// More blocks than can be asked: each is over twice the one before, and none is over 65535 bytes.
const BLOCKS: usize = 32;
const HEX: &[u8; 16] = b"0123456789abcdef";

/// The tree's form, read from its start.
struct Reader<'a> { bytes: &'a [u8], at: usize }

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], ()> {
        let part = self.bytes[self.at..].get(..count).ok_or(())?;
        self.at += count;
        Ok(part)
    }

    fn u16(&mut self) -> Result<usize, ()> {
        let p = self.take(2)?;
        Ok(p[0] as usize | (p[1] as usize) << 8)
    }

    /// A text: `None` is NULL; one that holds a zero byte is refused.
    fn text(&mut self) -> Result<Option<&'a [u8]>, ()> {
        let length = self.u16()?;
        if length == 0xFFFF { return Ok(None); }
        let t = self.take(length)?;
        if t.contains(&0) { Err(()) } else { Ok(Some(t)) }
    }
}

/// Writes `bytes` at `at`, which moves past them; what falls past the buffer's end is dropped.
fn write(buf: &mut [u8], at: &mut usize, bytes: &[u8]) {
    for &b in bytes {
        if let Some(slot) = buf.get_mut(*at) { *slot = b; }
        *at += 1;
    }
}

/// The original's printbuffer: `length` is that of the block it prints in, `sizes` the blocks asked so far.
struct Printer<'a> {
    buf: &'a mut [u8],
    offset: usize,
    length: usize,
    room: usize,
    sizes: [usize; BLOCKS],
    blocks: usize,
}

impl<'a> Printer<'a> {
    /// The allocator: a block of `size` bytes when the room holds it.
    fn allocate(&mut self, size: usize) -> Result<(), ()> {
        if size > self.room { return Err(()); }
        *self.sizes.get_mut(self.blocks).ok_or(())? = size;
        self.blocks += 1;
        self.length = size;
        Ok(())
    }

    /// `ensure`: a larger block when `needed` bytes, the offset and one more do not fit in this one.
    fn ensure(&mut self, needed: usize) -> Result<(), ()> {
        if self.length > 0 && self.offset >= self.length { return Err(()); }
        let count = needed + self.offset + 1;
        if count <= self.length { return Ok(()); }
        self.allocate(count * 2)
    }

    /// After `ensure(asked)`, writes `text` at the offset, which moves past it.
    fn put(&mut self, asked: usize, text: &[u8]) -> Result<(), ()> {
        self.ensure(asked)?;
        write(self.buf, &mut self.offset, text);
        Ok(())
    }

    /// After `ensure(asked)`, writes `text` at the offset, which stays: the length written is answered.
    fn leave(&mut self, asked: usize, text: &[u8]) -> Result<usize, ()> {
        self.ensure(asked)?;
        let mut at = self.offset;
        write(self.buf, &mut at, text);
        Ok(text.len())
    }

    /// `print_string_ptr`: the offset stays, and the length written is answered.
    fn string(&mut self, text: Option<&[u8]>) -> Result<usize, ()> {
        let Some(input) = text else { return self.leave(3, b"\"\"") };
        // the letter of a short escape, or 0
        let short = |b: u8| match b {
            b'"' | b'\\' => b,
            0x08 => b'b', 0x0c => b'f', b'\n' => b'n', b'\r' => b'r', b'\t' => b't',
            _ => 0,
        };
        let escapes: usize = input.iter().map(|&b| if short(b) != 0 { 1 } else if b < 32 { 5 } else { 0 }).sum();
        self.ensure(input.len() + escapes + 3)?;
        let mut at = self.offset;
        write(self.buf, &mut at, b"\"");
        for &b in input {
            if short(b) != 0 {
                write(self.buf, &mut at, &[b'\\', short(b)]);
            } else if b < 32 {
                write(self.buf, &mut at, &[b'\\', b'u', b'0', b'0', HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]]);
            } else {
                write(self.buf, &mut at, &[b]);
            }
        }
        write(self.buf, &mut at, b"\"");
        Ok(at - self.offset)
    }

    /// `print_number`, given the twelve bytes of the item: the offset moves past the text.
    fn number(&mut self, item: &[u8]) -> Result<(), ()> {
        let (mut bits, mut text) = ([0u8; 8], [0u8; 26]);
        bits.copy_from_slice(&item[..8]);
        let vi = i32::from_le_bytes([item[8], item[9], item[10], item[11]]);
        let n = number_text(u64::from_le_bytes(bits), vi, &mut text);
        self.put(n + 1, &text[..n])
    }

    /// `depth` tabs, in the `ensure` of the caller.
    fn tabs(&mut self, at: &mut usize, depth: usize) {
        for _ in 0..depth { write(self.buf, at, b"\t"); }
    }
}

pub fn answer(input: &[u8], out: &mut [u8]) -> Result<usize, ()> {
    if input.len() < 6 { return Err(()); }
    let room = input[0] as usize | (input[1] as usize) << 8;
    let prebuffer = input[2] as usize | (input[3] as usize) << 8;
    let format = input[4] != 0;
    let mut p = Printer { buf: &mut *out, offset: 0, length: 0, room, sizes: [0; BLOCKS], blocks: 0 };
    p.allocate(prebuffer)?;
    let mut r = Reader { bytes: input, at: 5 };
    // The open arrays and objects, the outermost first: the children each has still to print, and whether it is
    // an object. `depth` is their count: the original's `depth`.
    let (mut left, mut named, mut depth) = ([0usize; NESTING_LIMIT], [false; NESTING_LIMIT], 0usize);
    let mut kind = r.take(1)?[0];
    let end = 'print: loop {
        // print_value, of an item of the type `kind` whose name, if it has one, is read (and printed) already.
        // `printed` is the length of the text it leaves past the offset, `None` for an array or an object opened.
        let mut printed = Some(match kind {
            4 => p.leave(5, b"null")?,
            1 => p.leave(6, b"false")?,
            2 => p.leave(5, b"true")?,
            8 => {
                p.number(r.take(12)?)?;
                0
            }
            16 => p.string(r.text()?)?,
            128 => {
                let raw = r.text()?.ok_or(())?;
                p.leave(raw.len() + 1, raw)?
            }
            32 | 64 => {
                let count = r.u16()?;
                if depth >= NESTING_LIMIT { return Err(()); }
                match (kind == 64, format) {
                    (false, _) => p.put(1, b"[")?,
                    (true, false) => p.put(2, b"{")?,
                    (true, true) => p.put(3, b"{\n")?,
                }
                (left[depth], named[depth]) = (count, kind == 64);
                depth += 1;
                0
            }
            _ => return Err(()),
        }).filter(|_| kind != 32 && kind != 64);
        // What the array or the object the item lies in does next, until it has a child to print.
        loop {
            if let Some(tail) = printed {
                if depth == 0 {
                    break 'print p.offset + tail;
                }
                p.offset += tail; // update_offset
                match (named[depth - 1], left[depth - 1] > 0, format) {
                    (false, false, _) => {}
                    (false, true, false) | (true, true, false) => p.put(2, b",")?,
                    (false, true, true) => p.put(3, b", ")?,
                    (true, true, true) => p.put(3, b",\n")?,
                    (true, false, true) => p.put(2, b"\n")?,
                    (true, false, false) => p.put(1, b"")?,
                }
            }
            let top = depth - 1;
            if left[top] > 0 {
                left[top] -= 1;
                kind = r.take(1)?[0];
                if named[top] {
                    let name = r.text()?;
                    if format {
                        p.ensure(depth)?;
                        let mut at = p.offset;
                        p.tabs(&mut at, depth);
                        p.offset = at;
                    }
                    let tail = p.string(name)?;
                    p.offset += tail; // update_offset
                    if format { p.put(2, b":\t")? } else { p.put(1, b":")? }
                }
                break;
            }
            // no child left: the array or the object closes, and is itself an item printed
            printed = Some(match (named[top], format) {
                (false, _) => p.leave(2, b"]")?,
                (true, false) => p.leave(2, b"}")?,
                (true, true) => {
                    p.ensure(depth + 1)?;
                    let mut at = p.offset;
                    p.tabs(&mut at, depth - 1);
                    write(p.buf, &mut at, b"}");
                    at - p.offset
                }
            });
            depth = top;
        }
    };
    if r.at != input.len() { return Err(()); }
    let (sizes, blocks) = (p.sizes, p.blocks);
    let head = 1 + 2 * blocks;
    if head + end > out.len() { return Err(()); }
    out.copy_within(..end, head);
    out[0] = blocks as u8;
    for (i, &size) in sizes[..blocks].iter().enumerate() {
        out[1 + 2 * i..3 + 2 * i].copy_from_slice(&(size as u16).to_le_bytes());
    }
    Ok(head + end)
}
