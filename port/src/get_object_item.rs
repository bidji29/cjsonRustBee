//! The leaf `get_object_item`: cJSON's `get_object_item`, with `case_insensitive_strcmp`.
//! What it is given and what it answers: port/LEAVES.md.

const NUMBER: u8 = 8;
const STRING: u8 = 16;
const ARRAY: u8 = 32;
const OBJECT: u8 = 64;
const RAW: u8 = 128;

/// The next `n` bytes of the input, or a refusal when it is cut short.
fn take<'a>(input: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], ()> {
    let end = at.checked_add(n).ok_or(())?;
    let bytes = input.get(*at..end).ok_or(())?;
    *at = end;
    Ok(bytes)
}

fn byte(input: &[u8], at: &mut usize) -> Result<u8, ()> {
    Ok(take(input, at, 1)?[0])
}

fn count(input: &[u8], at: &mut usize) -> Result<u16, ()> {
    let bytes = take(input, at, 2)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// A text of the tree's form: `None` is the C `NULL`.
fn text<'a>(input: &'a [u8], at: &mut usize) -> Result<Option<&'a [u8]>, ()> {
    let length = count(input, at)?;
    if length == u16::MAX {
        return Ok(None);
    }
    let bytes = take(input, at, usize::from(length))?;
    if bytes.contains(&0) {
        return Err(());
    }
    Ok(Some(bytes))
}

/// Reads past what an item of type `kind` holds. One call for each level of nesting.
fn skip(input: &[u8], at: &mut usize, kind: u8) -> Result<(), ()> {
    match kind {
        NUMBER => {
            take(input, at, 12)?;
        }
        STRING | RAW => {
            text(input, at)?;
        }
        ARRAY | OBJECT => {
            for _ in 0..count(input, at)? {
                let child = byte(input, at)?;
                if kind == OBJECT {
                    text(input, at)?;
                }
                skip(input, at, child)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn answer(input: &[u8], out: &mut [u8]) -> Result<usize, ()> {
    if input.len() < 4 {
        return Err(());
    }
    let mut at = 0;
    let case_sensitive = byte(input, &mut at)? != 0;
    let sought = text(input, &mut at)?;
    let kind = byte(input, &mut at)?;

    // The whole item is read, found or not: a cut or a zero byte anywhere is a refusal.
    let mut found: Option<&[u8]> = None;
    if kind == ARRAY || kind == OBJECT {
        let mut searching = true;
        for _ in 0..count(input, &mut at)? {
            let start = at;
            let child = byte(input, &mut at)?;
            let name = if kind == OBJECT { text(input, &mut at)? } else { None };
            skip(input, &mut at, child)?;

            let want = match sought {
                Some(want) if searching => want,
                _ => continue,
            };
            let matches = match name {
                Some(name) if case_sensitive => name == want,
                Some(name) => name.eq_ignore_ascii_case(want),
                None => {
                    // With case, the first NULL name ends the lookup.
                    searching = !case_sensitive;
                    false
                }
            };
            if matches {
                found = Some(&input[start..at]);
                searching = false;
            }
        }
    } else {
        skip(input, &mut at, kind)?;
    }
    if at != input.len() {
        return Err(());
    }

    match found {
        Some(item) => {
            let length = item.len() + 1;
            let room = out.get_mut(..length).ok_or(())?;
            room[0] = 1;
            room[1..].copy_from_slice(item);
            Ok(length)
        }
        None => {
            *out.first_mut().ok_or(())? = 0;
            Ok(1)
        }
    }
}
