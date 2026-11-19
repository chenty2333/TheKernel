//! Text codecs for the scalar and enumerated attributes of `/sys/kernel/mm`.

use alloc::{format, string::String};

/// Parses an ASCII unsigned decimal value, optionally ending in a single
/// newline. This intentionally does not accept signs, other whitespace or
/// overflow.
pub fn parse_decimal(data: &[u8]) -> Option<u64> {
    let data = strip_newline(data);
    if data.is_empty() || !data.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(data).ok()?.parse().ok()
}

/// Parses a decimal value with the supplied inclusive upper limit.
pub fn parse_bounded_u32(data: &[u8], max: u32) -> Option<u32> {
    match parse_decimal(data) {
        Some(value) if value <= u64::from(max) => Some(value as u32),
        _ => None,
    }
}

/// Parses a decimal flag whose value is either zero or one.
pub fn parse_flag(data: &[u8]) -> Option<bool> {
    match parse_decimal(data) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

/// Renders a numeric boolean attribute with the terminating newline.
pub fn render_flag(value: bool) -> String {
    format!("{}\n", u8::from(value))
}

/// Finds an exact choice name, accepting one optional trailing newline.
pub fn match_choice(data: &[u8], names: &[&str]) -> Option<usize> {
    let text = core::str::from_utf8(strip_newline(data)).ok()?;
    names.iter().position(|name| *name == text)
}

/// Renders a space-separated choice list with brackets around the active
/// choice. An out-of-range index leaves every choice unbracketed.
pub fn render_choices(names: &[&str], active: usize) -> String {
    let mut out = String::new();
    for (index, name) in names.iter().enumerate() {
        if index != 0 {
            out.push(' ');
        }
        if index == active {
            out.push('[');
            out.push_str(name);
            out.push(']');
        } else {
            out.push_str(name);
        }
    }
    out.push('\n');
    out
}

fn strip_newline(data: &[u8]) -> &[u8] {
    data.strip_suffix(b"\n").unwrap_or(data)
}
