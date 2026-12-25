//! Short lines of text for the buttons of the window.

use streamchat_text::{Fonts, Lines, Look, Piece, Style};

/// The font of the plugin's own pages.
const FAMILY: &str = "Segoe UI Variable Text, Segoe UI, Noto Sans";
/// No line is longer, in pixels.
const LONGEST: f32 = 4000.0;

/// A line of text as coverage, one byte per pixel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub size: [u32; 2],
    /// Where the pen begins, seen from the upper left corner: at the left end, on the base line.
    pub pen: [i32; 2],
    /// How far the pen goes.
    pub width: f32,
    pub bytes: Vec<u8>,
}

pub fn write(fonts: &mut Fonts, text: &str, size: f32, weight: f32) -> Word {
    let style = Style {
        family: FAMILY.into(),
        size,
        weight,
        wide: 1.0,
        italic: false,
        spacing: 0.0,
        words: 0.0,
        line: 1.3,
        whole: false,
    };
    let lines = Lines { width: LONGEST, most: 1, merge: true, ..Lines::default() };
    let block = fonts.lay(&[Piece::Text(text, 0)], &[style], &lines);
    // Letters stand on quarters of a pixel across and on whole ones in height.
    let mut drawn = Vec::with_capacity(block.glyphs.len());
    for g in &block.glyphs {
        let quarters = (g.at[0] * 4.0).round() as i32;
        let base = block.letters.get(g.letter as usize).map_or(g.at[1], |l| l.base);
        let picture = fonts.draw(g.face, g.id, quarters.rem_euclid(4) as u8, Look::Plain);
        if let Some(p) = picture {
            let at = [quarters.div_euclid(4) + p.at[0], (g.at[1] - base).round() as i32 + p.at[1]];
            drawn.push((at, p));
        }
    }
    let edge = |f: fn(i32, i32) -> i32, of: &dyn Fn(&([i32; 2], _)) -> i32| drawn.iter().map(of).reduce(f).unwrap_or(0);
    let (left, top) = (edge(i32::min, &|d| d.0[0]), edge(i32::min, &|d| d.0[1]));
    let far = |a: usize| {
        let end = |d: &([i32; 2], streamchat_text::Picture)| d.0[a] + d.1.size[a] as i32;
        drawn.iter().map(end).max().unwrap_or(0)
    };
    let [w, h] = [(far(0) - left).max(0) as usize, (far(1) - top).max(0) as usize];
    let mut bytes = vec![0u8; w * h];
    for (at, p) in &drawn {
        let [wide, high] = p.size.map(|v| v as usize);
        let step = if p.colored { 4 } else { 1 };
        if wide == 0 || p.bytes.len() != wide * high * step {
            continue;
        }
        let (x, y) = ((at[0] - left) as usize, (at[1] - top) as usize);
        for (n, row) in p.bytes.chunks_exact(wide * step).enumerate() {
            let line = &mut bytes[(y + n) * w + x..][..wide];
            // Of a letter with colours of its own only the form is left.
            for (to, from) in line.iter_mut().zip(row.chunks_exact(step)) {
                *to = to.saturating_add(from[step - 1]);
            }
        }
    }
    Word { size: [w as u32, h as u32], pen: [-left, -top], width: block.size[0], bytes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_as_wide_as_its_letters() {
        let mut fonts = Fonts::new();
        let word = write(&mut fonts, "Готово", 13.0, 600.0);
        let [w, h] = word.size;
        assert!(word.width > 30.0 && word.width < 70.0, "{word:?}");
        assert!((w as f32 - word.width).abs() < 4.0 && (8..=16).contains(&h), "{:?} {}", word.size, word.width);
        assert_eq!(word.bytes.len(), (w * h) as usize);
        assert!(word.bytes.iter().any(|b| *b > 200));
        // The base line is at its bottom: no letter of this word goes below it.
        assert!((word.pen[1] - h as i32).abs() <= 1, "{:?} {:?}", word.pen, word.size);

        let large = write(&mut fonts, "Готово", 26.0, 600.0);
        assert!((large.width / word.width - 2.0).abs() < 0.1);
        assert_eq!(write(&mut fonts, "", 13.0, 400.0).size, [0, 0]);
        assert_eq!(write(&mut fonts, " ", 13.0, 400.0).size, [0, 0]);
        // Something else than letters.
        assert!(write(&mut fonts, "\u{1F600}!", 13.0, 400.0).size[0] > 10);
    }
}
