//! Moving, turning, stretching and tilting things in space.

/// Where the points of a flat thing end up: `[x', y', w] = plane * [x, y, 1]`, then divided by `w`.
/// The bottom row is `0 0 1` unless something is turned towards or away from the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane(pub [[f32; 3]; 3]);

impl Default for Plane {
    fn default() -> Plane {
        Plane::IDENTITY
    }
}

impl Plane {
    pub const IDENTITY: Plane = Plane([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    pub fn shift(x: f32, y: f32) -> Plane {
        Plane([[1.0, 0.0, x], [0.0, 1.0, y], [0.0, 0.0, 1.0]])
    }

    pub fn scale(x: f32, y: f32) -> Plane {
        Plane([[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, 1.0]])
    }

    /// Clockwise, in degrees.
    pub fn turn(degrees: f32) -> Plane {
        let (s, c) = degrees.to_radians().sin_cos();
        Plane([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]])
    }

    /// Leans to the right, in degrees.
    pub fn skew(degrees: f32) -> Plane {
        Plane([[1.0, -degrees.to_radians().tan(), 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])
    }

    /// Turned around the horizontal axis (`x`: the top goes away from the viewer) and the vertical
    /// one (`y`: the right side goes away), in degrees, seen from `far` pixels away.
    pub fn flip(x: f32, y: f32, far: f32) -> Plane {
        let ((sx, cx), (sy, cy)) = (x.to_radians().sin_cos(), y.to_radians().sin_cos());
        let far = far.max(1.0);
        // Depth of a point after both turns; positive is away from the viewer.
        let (dx, dy) = (sy, -sx * cy);
        Plane([[cy, sx * sy, 0.0], [0.0, cx, 0.0], [dx / far, dy / far, 1.0]])
    }

    /// First `self`, then `next`.
    pub fn then(&self, next: &Plane) -> Plane {
        let (a, b) = (&next.0, &self.0);
        let mut m = [[0.0; 3]; 3];
        for (row, out) in m.iter_mut().enumerate() {
            for (col, v) in out.iter_mut().enumerate() {
                *v = a[row][0] * b[0][col] + a[row][1] * b[1][col] + a[row][2] * b[2][col];
            }
        }
        Plane(m)
    }

    /// The same movement around another point than the origin.
    pub fn around(&self, x: f32, y: f32) -> Plane {
        Plane::shift(-x, -y).then(self).then(&Plane::shift(x, y))
    }

    /// A corner of a quad (`x`, `y`, `w`) moved along.
    pub fn corner(&self, c: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        let (x, y) = (c[0], c[1]);
        let w = m[2][0] * x + m[2][1] * y + m[2][2];
        // Behind the viewer: keep it far out instead of letting it flip over.
        let w = w.max(0.001);
        [(m[0][0] * x + m[0][1] * y + m[0][2]) / w, (m[1][0] * x + m[1][1] * y + m[1][2]) / w, c[2] * w]
    }

    pub fn point(&self, x: f32, y: f32) -> [f32; 2] {
        let [x, y, _] = self.corner([x, y, 1.0]);
        [x, y]
    }

    /// Whether it only moves things, and by how much.
    pub fn as_shift(&self) -> Option<[f32; 2]> {
        let m = &self.0;
        (m[0][0] == 1.0 && m[0][1] == 0.0 && m[1][0] == 0.0 && m[1][1] == 1.0 && m[2] == [0.0, 0.0, 1.0])
            .then(|| [m[0][2], m[1][2]])
    }

    /// The way back; nothing when everything was squeezed into a line.
    pub fn back(&self) -> Option<Plane> {
        let m = &self.0;
        let minor = |r: usize, c: usize| {
            let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
            m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
        };
        let det = m[0][0] * minor(0, 0) + m[0][1] * minor(0, 1) + m[0][2] * minor(0, 2);
        if det.abs() < 1e-9 || !det.is_finite() {
            return None;
        }
        let mut out = [[0.0; 3]; 3];
        for (r, row) in out.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = minor(c, r) / det;
            }
        }
        Some(Plane(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) {
        assert!((a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01, "{a:?} != {b:?}");
    }

    #[test]
    fn steps_follow_one_another() {
        let p = Plane::scale(2.0, 2.0).then(&Plane::turn(90.0)).then(&Plane::shift(10.0, 0.0));
        close(p.point(1.0, 0.0), [10.0, 2.0]);
        close(Plane::turn(180.0).around(5.0, 5.0).point(5.0, 6.0), [5.0, 4.0]);
        assert_eq!(Plane::shift(3.0, 4.0).as_shift(), Some([3.0, 4.0]));
        assert_eq!(p.as_shift(), None);
    }

    #[test]
    fn the_way_back_leads_back() {
        let p = Plane::flip(30.0, -40.0, 600.0).then(&Plane::turn(17.0)).then(&Plane::shift(80.0, -20.0));
        let [x, y] = p.point(120.0, 45.0);
        close(p.back().unwrap().point(x, y), [120.0, 45.0]);
        assert_eq!(Plane::scale(0.0, 1.0).back(), None);
    }

    #[test]
    fn what_turns_away_gets_smaller() {
        // The right side goes away from the viewer: it ends up shorter and closer to the middle.
        let p = Plane::flip(0.0, 60.0, 500.0);
        let [right, left] = [p.corner([100.0, 50.0, 1.0]), p.corner([-100.0, 50.0, 1.0])];
        assert!(right[0].abs() < left[0].abs() && right[1] < left[1] && right[2] > left[2]);
        // The top goes away: it ends up narrower than the bottom.
        let p = Plane::flip(60.0, 0.0, 500.0);
        let [top, bottom] = [p.corner([100.0, -50.0, 1.0]), p.corner([100.0, 50.0, 1.0])];
        assert!(top[0] < bottom[0]);
    }
}
