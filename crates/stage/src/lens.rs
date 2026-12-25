//! What happens to the finished picture of the chat.

use std::f32::consts::TAU;

use streamchat_draw::{Lens as Glass, Plane};

use crate::chat::Now;
use crate::design::Lens;

/// Nothing when the design leaves the picture alone. `scale`: pixels of the picture per pixel of
/// the design.
pub fn glass(lens: &Lens, size: [u32; 2], scale: f32, now: Now) -> Option<Glass> {
    let size = size.map(|v| v.max(1) as f32);
    // Whatever repeats, repeats after an hour: small numbers stay exact.
    let time = (now / 1000.0).rem_euclid(3600.0) as f32;
    let wave = lens.wave / 100.0;
    let glass = Glass {
        tilt: tilt(lens, size),
        curve: lens.curve / 100.0,
        wave: if wave > 0.0 {
            [wave * 26.0 * scale, TAU / (size[1] * 0.4).max(60.0), (time * lens.wave_speed / 100.0 * 2.2) % TAU]
        } else {
            [0.0; 3]
        },
        glitch: lens.glitch / 100.0,
        pixels: lens.pixels * scale,
        split: lens.split * scale,
        glow: lens.glow / 100.0,
        hue: lens.hue.to_radians(),
        gray: lens.gray / 100.0,
        lines: lens.lines / 100.0,
        noise: lens.noise / 100.0,
        alpha: lens.alpha / 100.0,
        time,
    };
    (Glass { time: 0.0, ..glass } != Glass::default()).then_some(glass)
}

/// Whether the design leaves the picture as it is.
pub fn is_clear(lens: &Lens) -> bool {
    glass(lens, [100, 100], 1.0, 0.0).is_none()
}

/// Whether the picture changes even when the chat stands still.
pub fn moves(lens: &Lens) -> bool {
    (lens.wave > 0.0 && lens.wave_speed > 0.0) || lens.glitch > 0.0 || lens.noise > 0.0
}

/// For a place on the screen the place in the picture. The turned picture is made as large as
/// still fits, and the edge that comes towards the viewer stays at the edge of the source: a chat
/// that leans back still stands on the ground.
fn tilt(lens: &Lens, [w, h]: [f32; 2]) -> Plane {
    if lens.tilt_x == 0.0 && lens.tilt_y == 0.0 && lens.turn == 0.0 {
        return Plane::IDENTITY;
    }
    let turned = Plane::shift(-w / 2.0, -h / 2.0)
        .then(&Plane::flip(lens.tilt_x, lens.tilt_y, w.max(h) * 1.6))
        .then(&Plane::turn(lens.turn));
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for [x, y] in [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]] {
        let [x, y] = turned.point(x, y);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    let fit = (w / (b[2] - b[0]).max(1.0)).min(h / (b[3] - b[1]).max(1.0));
    let side = |from: [f32; 2], to: [f32; 2]| {
        let (from, to) = (turned.point(from[0], from[1]), turned.point(to[0], to[1]));
        (to[0] - from[0]).hypot(to[1] - from[1])
    };
    // Which of two opposite edges is nearer: that one looks longer.
    let nearer = |first: f32, second: f32| match first - second {
        d if d.abs() < 0.01 => 0.5,
        d if d > 0.0 => 0.0,
        _ => 1.0,
    };
    let col = nearer(side([0.0, 0.0], [0.0, h]), side([w, 0.0], [w, h]));
    let row = nearer(side([0.0, 0.0], [w, 0.0]), side([0.0, h], [w, h]));
    let there = turned
        .then(&Plane::shift(-b[0], -b[1]))
        .then(&Plane::scale(fit, fit))
        .then(&Plane::shift((w - (b[2] - b[0]) * fit) * col, (h - (b[3] - b[1]) * fit) * row));
    let Some(back) = there.back() else { return Plane::IDENTITY };
    Plane::scale(w, h).then(&back).then(&Plane::scale(1.0 / w, 1.0 / h))
}

/// Where in the picture before the lens something is that is seen at `x`, `y`: enough to find
/// what was clicked.
pub fn under(lens: &Lens, size: [u32; 2], x: f32, y: f32) -> [f32; 2] {
    let size = size.map(|v| v.max(1) as f32);
    let [u, v] = tilt(lens, size).point(x / size[0], y / size[1]);
    let [cx, cy] = [u * 2.0 - 1.0, v * 2.0 - 1.0];
    let k = 1.0 + lens.curve / 100.0 * 0.25 * (cx * cx + cy * cy);
    [(cx * k + 1.0) / 2.0 * size[0], (cy * k + 1.0) / 2.0 * size[1]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_design_has_no_lens() {
        assert_eq!(glass(&Lens::default(), [400, 600], 1.0, 5.0), None);
        assert!(glass(&Lens { gray: 50.0, ..Lens::default() }, [400, 600], 1.0, 5.0).is_some());
        assert!(!moves(&Lens { gray: 50.0, ..Lens::default() }));
        assert!(moves(&Lens { glitch: 5.0, ..Lens::default() }));
    }

    #[test]
    fn a_tilted_picture_fits_into_the_source() {
        for (x, y, turn) in [(50.0, 0.0, 0.0), (0.0, -40.0, 0.0), (20.0, 30.0, 15.0)] {
            let lens = Lens { tilt_x: x, tilt_y: y, turn, ..Lens::default() };
            let there = tilt(&lens, [400.0, 600.0]).back().unwrap();
            let mut touch = f32::MAX;
            for [u, v] in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
                let [a, b] = there.point(u, v);
                assert!((-0.001..=1.001).contains(&a) && (-0.001..=1.001).contains(&b), "{a} {b}");
                touch = touch.min(a.min(b).min(1.0 - a).min(1.0 - b));
            }
            assert!(touch.abs() < 0.002, "it could be larger: {touch}");
        }
        // Leaning back: the lower edge is the near one and stays where it was.
        let lens = Lens { tilt_x: 50.0, ..Lens::default() };
        let there = tilt(&lens, [400.0, 600.0]).back().unwrap();
        for (u, x) in [(0.0, 0.0), (1.0, 1.0)] {
            let [a, b] = there.point(u, 1.0);
            assert!((a - x).abs() < 0.002 && (b - 1.0).abs() < 0.002, "{a} {b}");
        }
    }
}
