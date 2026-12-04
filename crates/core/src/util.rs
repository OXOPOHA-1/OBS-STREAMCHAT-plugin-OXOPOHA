//! Small helpers shared by the connectors.

/// A stable, bright colour for a user name, for platforms (or users) that do not provide one.
///
/// The exact arithmetic matters: the colour of a given name must not change between versions,
/// and pages may compute the same value. It mirrors the original JavaScript, including its
/// signed 32-bit shifts (which make some names slightly less saturated).
pub fn name_color(name: &str) -> String {
    let mut h: u32 = 0;
    for ch in name.to_lowercase().chars() {
        h = h.wrapping_mul(31).wrapping_add(ch as u32);
    }
    let signed = h as i32;
    let hue = f64::from(h % 360);
    let sat = f64::from(70 + (signed >> 9) % 20);
    let light = f64::from(62 + (signed >> 13) % 12);
    hsl_to_hex(hue, sat, light)
}

fn hsl_to_hex(h: f64, s: f64, l: f64) -> String {
    let (s, l) = (s / 100.0, l / 100.0);
    let k = |n: f64| (n + h / 30.0) % 12.0;
    let a = s * l.min(1.0 - l);
    let f = |n: f64| l - a * (-1.0f64).max((k(n) - 3.0).min((9.0 - k(n)).min(1.0)));
    let byte = |x: f64| ((x * 255.0 + 0.5).floor().clamp(0.0, 255.0)) as u8;
    format!("#{:02x}{:02x}{:02x}", byte(f(0.0)), byte(f(8.0)), byte(f(4.0)))
}

/// Cuts a string to at most `max` characters (not bytes).
pub fn truncate_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// A short, stable, non-cryptographic hash in base 36 (FNV-1a), for ids built from content.
pub fn hash36(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut out = Vec::new();
    loop {
        let d = (h % 36) as u8;
        out.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        h /= 36;
        if h == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_colors_match_the_original() {
        // Values produced by the JavaScript implementation.
        let expected = [
            ("user10", "#4dcb95"),
            ("", "#e25a5a"),
            ("Ann", "#a384f0"),
            ("@viewer78", "#eddc7d"),
            ("Макс", "#ef61df"),
            ("xQc", "#58ee5d"),
            ("bratishkinoff", "#c3bf41"),
            ("nightbot", "#b573f2"),
            ("Zoë", "#f254c3"),
            ("日本語", "#77eea5"),
            ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "#f24a60"),
        ];
        for (name, color) in expected {
            assert_eq!(name_color(name), color, "{name}");
        }
        assert_eq!(name_color("Ann"), name_color("ann"));
    }

    #[test]
    fn truncation_counts_characters() {
        assert_eq!(truncate_chars("привет", 3), "при");
        assert_eq!(truncate_chars("hi", 10), "hi");
        assert_eq!(hash36("abc"), hash36("abc"));
        assert_ne!(hash36("abc"), hash36("abd"));
    }
}
