//! The leaf `get_array_item`: cJSON_GetArrayItem over the tree's byte form. What it answers: port/LEAVES.md.

/// The two-byte number at `at`, low byte first.
fn two(input: &[u8], at: usize) -> Result<usize, ()> {
    match input.get(at..at + 2) {
        Some(&[low, high]) => Ok(usize::from(low) | usize::from(high) << 8),
        _ => Err(()),
    }
}

/// Where the text that begins at `at` ends. A text holding a zero byte is refused.
fn text(input: &[u8], at: usize) -> Result<usize, ()> {
    let length = two(input, at)?;
    let start = at + 2;
    if length == 0xFFFF {
        return Ok(start);
    }
    let bytes = input.get(start..start + length).ok_or(())?;
    if bytes.contains(&0) {
        return Err(());
    }
    Ok(start + length)
}

/// Where the item that begins at `at` ends, its children included. One call for each level of nesting.
fn item(input: &[u8], at: usize, named: bool) -> Result<usize, ()> {
    let kind = *input.get(at).ok_or(())?;
    let mut end = at + 1;
    if named {
        end = text(input, end)?;
    }
    match kind {
        8 => end += 12,
        16 | 128 => end = text(input, end)?,
        32 | 64 => {
            let count = two(input, end)?;
            end += 2;
            for _ in 0..count {
                end = item(input, end, kind == 64)?;
            }
        }
        _ => {}
    }
    if end > input.len() {
        return Err(());
    }
    Ok(end)
}

pub fn answer(input: &[u8], out: &mut [u8]) -> Result<usize, ()> {
    // A negative index reads as more than any count of children, so it finds nothing.
    let index = match input.get(..4) {
        Some(&[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]),
        _ => return Err(()),
    };
    let kind = *input.get(4).ok_or(())?;
    let mut found: &[u8] = &[];
    let end = if kind == 32 || kind == 64 {
        let count = two(input, 5)?;
        let mut at = 7;
        for position in 0..count {
            let next = item(input, at, kind == 64)?;
            if position as u32 == index {
                found = input.get(at..next).ok_or(())?;
            }
            at = next;
        }
        at
    } else {
        item(input, 4, false)?
    };
    if end != input.len() {
        return Err(());
    }
    // An item takes a byte at least: nothing found is the only empty slice.
    let total = 1 + found.len();
    let room = out.get_mut(..total).ok_or(())?;
    room[0] = u8::from(!found.is_empty());
    room[1..].copy_from_slice(found);
    Ok(total)
}
