//! Name colours that can be read: people choose any colour, also black on black.

pub(super) type Rgb = [u8; 3];

/// The colour of a name without a usable one.
const FALLBACK: Rgb = [0x9e, 0xe7, 0xb7];

/// `#rgb` or `#rrggbb`; an alpha at the end is ignored.
pub(super) fn parse(color: &str) -> Option<Rgb> {
    let hex = color.strip_prefix('#')?;
    if !(3..=8).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let full: String =
        if hex.len() <= 4 { hex.chars().take(3).flat_map(|c| [c, c]).collect() } else { hex.chars().take(6).collect() };
    let n = u32::from_str_radix(&full, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// The colour as it reads on a dark background and on a light one.
pub(super) fn readable(color: &str) -> (Rgb, Rgb) {
    let rgb = parse(color).unwrap_or(FALLBACK);
    (on_dark(rgb), on_light(rgb))
}

/// The same colour, as much lighter as it takes to read letters in it on something dark. Judged
/// by brightness as the eye sees it: pure blue is "medium" by its numbers, but nearly invisible
/// on black.
pub(crate) fn on_dark(rgb: Rgb) -> Rgb {
    const ENOUGH: f64 = 0.21;
    if luminance(rgb) >= ENOUGH {
        return rgb;
    }
    let [hue, sat, mut light] = to_hsl(rgb);
    let mut out = rgb;
    while luminance(out) < ENOUGH && light < 1.0 {
        light += 0.01;
        out = from_hsl(hue, sat, light);
    }
    out
}

/// The same colour, dark enough for letters on something light.
pub(crate) fn on_light(rgb: Rgb) -> Rgb {
    if luminance(rgb) <= 0.17 {
        return rgb;
    }
    let [hue, sat, light] = to_hsl(rgb);
    let (sat, mut light) = (sat.min(0.85), light.min(0.6));
    let mut out = from_hsl(hue, sat, light);
    for _ in 0..20 {
        if luminance(out) <= 0.17 {
            break;
        }
        light -= 0.03;
        out = from_hsl(hue, sat, light);
    }
    out
}

/// What something in a soft colour stands on, or is itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ground {
    Dark,
    Light,
    /// On nothing: whatever the game shows is behind it.
    Open,
    /// It is a disc with a white letter on it.
    Disc,
    /// It is a box itself, for dark letters or for white ones.
    Pale,
    Deep,
}

/// The same hue, but no louder and no darker than anybody else's: names of twenty people next to
/// each other then look like one design instead of a box of felt pens.
pub(crate) fn soft(rgb: Rgb, on: Ground) -> Rgb {
    let [_, a, b] = to_oklab(rgb);
    let strong = a.hypot(b);
    let (bright, most) = match on {
        Ground::Dark => (0.81, 0.115),
        Ground::Light => (0.5, 0.14),
        Ground::Open => (0.88, 0.09),
        Ground::Disc => (0.6, 0.12),
        Ground::Pale => (0.93, 0.05),
        Ground::Deep => (0.32, 0.075),
    };
    let (a, b) = if strong < 1e-6 { (0.0, 0.0) } else { (a / strong, b / strong) };
    let mut much = strong.min(most);
    loop {
        // Not every strength exists on a screen at this brightness.
        let out = from_oklab([bright, a * much, b * much]);
        if much <= 0.0 || out.iter().all(|v| (-0.0005..=1.0005).contains(v)) {
            return on_screen(out);
        }
        much -= 0.004;
    }
}

/// The same colour by so many percent of the way lighter (up to white) or, below 0, darker.
pub(crate) fn toned(rgb: Rgb, light: i8) -> Rgb {
    let part = f64::from(light.unsigned_abs().min(100)) / 100.0;
    let end = if light > 0 { 1.0 } else { 0.0 };
    let [bright, a, b] = to_oklab(rgb);
    on_screen(from_oklab([bright + (end - bright) * part, a * (1.0 - part), b * (1.0 - part)]))
}

/// The same colour so many degrees further on the wheel of colours, as bright as before and as strong
/// as a screen can show it.
pub(crate) fn turned(rgb: Rgb, degrees: u16) -> Rgb {
    if degrees == 0 {
        return rgb;
    }
    let [bright, a, b] = to_oklab(rgb);
    let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
    let (a, b) = (a * cos - b * sin, a * sin + b * cos);
    let with = |strong: f64| from_oklab([bright, a * strong, b * strong]);
    let mut strong = 1.0;
    while strong > 0.0 && with(strong).iter().any(|v| !(-0.001..=1.001).contains(v)) {
        strong -= 0.02;
    }
    on_screen(with(strong.max(0.0)))
}

fn on_screen(linear: [f64; 3]) -> Rgb {
    linear.map(|v| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    })
}

fn linear(v: u8) -> f64 {
    let x = f64::from(v) / 255.0;
    if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}

/// Björn Ottosson's Oklab: brightness as the eye sees it, then two directions of colour.
fn to_oklab(rgb: Rgb) -> [f64; 3] {
    let [r, g, b] = rgb.map(linear);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

/// Linear red, green and blue; outside of 0 to 1 there is no such colour on a screen.
fn from_oklab([bright, a, b]: [f64; 3]) -> [f64; 3] {
    let l = (bright + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (bright - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (bright - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
}

fn luminance(rgb: Rgb) -> f64 {
    0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
}

/// Hue in degrees, saturation and lightness from 0 to 1.
fn to_hsl(rgb: Rgb) -> [f64; 3] {
    let [r, g, b] = rgb.map(|v| f64::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let light = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return [0.0, 0.0, light];
    }
    let sat = if light > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let sixth = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [sixth * 60.0, sat, light]
}

fn from_hsl(hue: f64, sat: f64, light: f64) -> Rgb {
    let a = sat * light.min(1.0 - light);
    [0.0, 8.0, 4.0].map(|n: f64| {
        let k = (n + hue / 30.0) % 12.0;
        let v = light - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (255.0 * v).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_as_browsers_do() {
        assert_eq!(parse("#F00"), Some([255, 0, 0]));
        assert_eq!(parse("#0f08"), Some([0, 255, 0]));
        assert_eq!(parse("#12345678"), Some([0x12, 0x34, 0x56]));
        for bad in ["", "red", "#", "#12", "#123456789", "#ggg", "#ééé", "123456"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn soft_colours_are_equally_bright_and_keep_their_hue() {
        for on in [Ground::Dark, Ground::Light, Ground::Open, Ground::Disc, Ground::Pale, Ground::Deep] {
            let all: Vec<Rgb> =
                ["#ff0000", "#00ff00", "#0000ff", "#ffff00", "#8a2be2", "#ff69b4", "#808080", "#000000"]
                    .iter()
                    .map(|c| soft(parse(c).unwrap(), on))
                    .collect();
            let bright: Vec<f64> = all.iter().map(|c| to_oklab(*c)[0]).collect();
            assert!(bright.iter().all(|b| (b - bright[0]).abs() < 0.02), "{all:?}");
            let [red, green, blue, .., grey, black] = all[..] else { panic!() };
            assert!(red[0] > red[1] && red[0] > red[2], "{red:?}");
            assert!(green[1] > green[0] && green[1] > green[2], "{green:?}");
            assert!(blue[2] > blue[0] && blue[2] > blue[1], "{blue:?}");
            // Grey stays grey.
            for c in [grey, black] {
                assert!(c[0].abs_diff(c[1]) <= 1 && c[1].abs_diff(c[2]) <= 1, "{c:?}");
            }
        }
    }

    #[test]
    fn tones_go_to_white_and_to_black() {
        let red = [0xe0, 0x30, 0x20];
        assert_eq!((toned(red, 0), toned(red, 100), toned(red, -100)), (red, [255; 3], [0; 3]));
        let bright: Vec<f64> = [-60, -20, 0, 20, 60].iter().map(|v| to_oklab(toned(red, *v))[0]).collect();
        assert!(bright.windows(2).all(|w| w[1] > w[0] + 0.05), "{bright:?}");
    }

    #[test]
    fn a_colour_can_be_turned_round_the_wheel() {
        let blue = parse("#5b8cff").unwrap();
        assert_eq!(turned(blue, 0), blue);
        for degrees in (20..360).step_by(20) {
            let c = turned(blue, degrees);
            assert!((to_oklab(c)[0] - to_oklab(blue)[0]).abs() < 0.02, "{degrees}: {c:?}");
            assert_ne!(c, blue);
        }
        let [r, g, b] = turned(blue, 100);
        assert!(r > g && r > b, "{r} {g} {b}");
        // Without a colour there is nothing to turn.
        assert_eq!(turned([128; 3], 90), [128; 3]);
    }

    #[test]
    fn letters_can_be_read_on_the_pale_and_the_deep_colour_of_everybody() {
        for c in ["#ff0000", "#00ff00", "#0000ff", "#ffff00", "#ffffff", "#000000", "#ff69b4"] {
            let rgb = parse(c).unwrap();
            let (pale, deep) = (luminance(soft(rgb, Ground::Pale)), luminance(soft(rgb, Ground::Deep)));
            assert!((pale + 0.05) / 0.06 > 12.0 && 1.05 / (deep + 0.05) > 10.0, "{c}: {pale} {deep}");
        }
    }

    #[test]
    fn names_can_be_read_on_any_background() {
        // Bright or dark enough: left alone.
        for (given, dark, light) in [
            ("#0000FF", [112, 112, 255], [0, 0, 255]),
            ("#8a0000", [255, 0, 0], [0x8a, 0, 0]),
            ("#000000", [128, 128, 128], [0, 0, 0]),
            ("#ffffff", [255, 255, 255], [107, 107, 107]),
            ("#9acd32", [0x9a, 0xcd, 0x32], [89, 119, 29]),
            ("#5f3", [0x55, 0xff, 0x33], [30, 127, 10]),
            ("no colour", FALLBACK, [30, 123, 62]),
        ] {
            assert_eq!(readable(given), (dark, light), "{given}");
        }
        for c in ["#000000", "#0000ff", "#8a0000", "#ffffff", "#ffff00", "#00ff00", "#9ee7b7", "#123"] {
            let (dark, light) = readable(c);
            assert!(luminance(dark) >= 0.2, "{c} on dark: {dark:?}");
            assert!(luminance(light) <= 0.18, "{c} on light: {light:?}");
        }
    }
}
