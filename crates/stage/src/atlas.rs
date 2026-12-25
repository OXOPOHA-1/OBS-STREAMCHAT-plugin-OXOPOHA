//! The textures that letters, signs and emotes are kept in, many to a page: a graphics card draws
//! everything from one page in one go.

use streamchat_draw::{Format, Load, Tex};

/// The side of an ordinary page, in pixels.
const PAGE: u32 = 1024;
/// Free pixels around every picture, so that its neighbours never shine through.
const RIM: u32 = 1;

/// Where a picture is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    page: u32,
    /// Without the rim.
    at: [u32; 2],
    pub size: [u32; 2],
}

/// What the rim around a picture looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rim {
    /// Empty: the edge fades out softly when the picture is turned or enlarged.
    Clear,
    /// Like the outermost pixels: for pictures that are cut to a shape or laid side by side.
    Same,
}

struct Shelf {
    top: u32,
    height: u32,
    /// Free stretches from left to right: where they begin and how long they are.
    free: Vec<[u32; 2]>,
}

struct Page {
    tex: Tex,
    format: Format,
    size: [u32; 2],
    shelves: Vec<Shelf>,
    used: u32,
}

#[derive(Default)]
pub struct Atlas {
    pages: Vec<Option<Page>>,
    names: u32,
    loads: Vec<Load>,
}

impl Atlas {
    /// A name for a texture that is not one of the pages.
    pub fn name(&mut self) -> Tex {
        self.names += 1;
        Tex(self.names)
    }

    /// Adds a change of a texture that is not one of the pages.
    pub fn load(&mut self, load: Load) {
        self.loads.push(load);
    }

    /// What has changed since the last call, in order.
    pub fn take_loads(&mut self, into: &mut Vec<Load>) {
        into.append(&mut self.loads);
    }

    pub fn put(&mut self, format: Format, size: [u32; 2], bytes: &[u8], rim: Rim) -> Option<Cell> {
        let [w, h] = size;
        if w == 0 || h == 0 || bytes.len() != (w * h) as usize * format.bytes() {
            return None;
        }
        let need = [w + 2 * RIM, h + 2 * RIM];
        let found = (0..self.pages.len()).find_map(|i| {
            let page = self.pages[i].as_mut().filter(|p| p.format == format)?;
            page.take(need).map(|at| (i as u32, at))
        });
        let (page, at) = match found {
            Some(place) => place,
            None => {
                let side = if need[0] > PAGE || need[1] > PAGE { need } else { [PAGE; 2] };
                let i = self.add_page(format, side);
                (i, self.pages[i as usize].as_mut()?.take(need)?)
            }
        };
        let tex = self.pages[page as usize].as_ref()?.tex;
        self.loads.push(Load::Part { tex, at, size: need, bytes: with_rim(size, bytes, format.bytes(), rim) });
        Some(Cell { page, at: [at[0] + RIM, at[1] + RIM], size })
    }

    fn add_page(&mut self, format: Format, size: [u32; 2]) -> u32 {
        let tex = self.name();
        self.loads.push(Load::New { tex, format, size });
        let page = Some(Page { tex, format, size, shelves: Vec::new(), used: 0 });
        match self.pages.iter().position(Option::is_none) {
            Some(i) => {
                self.pages[i] = page;
                i as u32
            }
            None => {
                self.pages.push(page);
                self.pages.len() as u32 - 1
            }
        }
    }

    /// The place can be used for something else.
    pub fn free(&mut self, cell: Cell) {
        let Some(page) = self.pages.get_mut(cell.page as usize).and_then(Option::as_mut) else { return };
        page.give([cell.at[0] - RIM, cell.at[1] - RIM], cell.size[0] + 2 * RIM);
        if page.used == 0 {
            self.loads.push(Load::Drop(page.tex));
            self.pages[cell.page as usize] = None;
        }
    }

    /// Everything that was put here is gone; new textures get new names.
    pub fn forget(&mut self) {
        self.loads.clear();
        self.loads.extend(self.pages.drain(..).flatten().map(|p| Load::Drop(p.tex)));
    }

    /// The texture and the part of it a picture takes: left, top, right, bottom, 0 to 1.
    pub fn look_up(&self, cell: Cell) -> Option<(Tex, [f32; 4])> {
        let page = self.pages.get(cell.page as usize)?.as_ref()?;
        let [w, h] = page.size.map(|v| v as f32);
        let [x, y, cw, ch] = [cell.at[0], cell.at[1], cell.size[0], cell.size[1]].map(|v| v as f32);
        Some((page.tex, [x / w, y / h, (x + cw) / w, (y + ch) / h]))
    }

    /// How much memory all pages of this kind take.
    pub fn bytes(&self, format: Format) -> usize {
        let pages = self.pages.iter().flatten().filter(|p| p.format == format);
        pages.map(|p| (p.size[0] * p.size[1]) as usize * format.bytes()).sum()
    }
}

impl Page {
    fn take(&mut self, [w, h]: [u32; 2]) -> Option<[u32; 2]> {
        // Shelves come in steps, so that letters of about the same height share one.
        let height = h.next_multiple_of(if h < 64 { 4 } else { 16 }).min(self.size[1]);
        let fits = |s: &Shelf| s.height >= h && s.height <= height + height / 4;
        for s in self.shelves.iter_mut().filter(|s| fits(s)) {
            if let Some(i) = s.free.iter().position(|f| f[1] >= w) {
                let x = s.free[i][0];
                s.free[i] = [x + w, s.free[i][1] - w];
                if s.free[i][1] == 0 {
                    s.free.remove(i);
                }
                self.used += 1;
                return Some([x, s.top]);
            }
        }
        let top = self.shelves.last().map_or(0, |s| s.top + s.height);
        if top + height > self.size[1] || w > self.size[0] {
            return None;
        }
        let free = if w < self.size[0] { vec![[w, self.size[0] - w]] } else { Vec::new() };
        self.shelves.push(Shelf { top, height, free });
        self.used += 1;
        Some([0, top])
    }

    fn give(&mut self, [x, y]: [u32; 2], w: u32) {
        let Some(s) = self.shelves.iter_mut().find(|s| s.top == y) else { return };
        let i = s.free.partition_point(|f| f[0] < x);
        s.free.insert(i, [x, w]);
        if s.free.get(i + 1).is_some_and(|next| next[0] == x + w) {
            s.free[i][1] += s.free.remove(i + 1)[1];
        }
        if i > 0 && s.free[i - 1][0] + s.free[i - 1][1] == x {
            s.free[i - 1][1] += s.free.remove(i)[1];
        }
        self.used -= 1;
        // Empty shelves at the end make room for ones of another height.
        while self.shelves.last().is_some_and(|s| s.free == [[0, self.size[0]]]) {
            self.shelves.pop();
        }
    }
}

fn with_rim([w, h]: [u32; 2], bytes: &[u8], depth: usize, rim: Rim) -> Vec<u8> {
    let (w, h, r) = (w as usize, h as usize, RIM as usize);
    let mut out = vec![0; (w + 2 * r) * (h + 2 * r) * depth];
    let row = (w + 2 * r) * depth;
    for y in 0..h + 2 * r {
        let inside = (r..h + r).contains(&y);
        if !inside && rim == Rim::Clear {
            continue;
        }
        let from = &bytes[(y.clamp(r, h + r - 1) - r) * w * depth..][..w * depth];
        let to = &mut out[y * row..][..row];
        to[r * depth..][..w * depth].copy_from_slice(from);
        if rim == Rim::Same {
            for k in 0..r {
                to[k * depth..][..depth].copy_from_slice(&from[..depth]);
                to[(w + r + k) * depth..][..depth].copy_from_slice(&from[(w - 1) * depth..]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_never_share_a_pixel_and_their_place_is_used_again() {
        let mut a = Atlas::default();
        let mut cells: Vec<Cell> = Vec::new();
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for round in 0..4000 {
            if cells.len() > 400 || (round % 3 == 2 && !cells.is_empty()) {
                let i = next(cells.len() as u32) as usize;
                a.free(cells.swap_remove(i));
                continue;
            }
            let size = [1 + next(90), 1 + next(60)];
            let c = a.put(Format::Mask, size, &vec![1; (size[0] * size[1]) as usize], Rim::Clear).unwrap();
            for o in cells.iter().filter(|o| o.page == c.page) {
                let apart = |k: usize| c.at[k] >= o.at[k] + o.size[k] + 2 || o.at[k] >= c.at[k] + c.size[k] + 2;
                assert!(apart(0) || apart(1), "{c:?} {o:?}");
            }
            cells.push(c);
        }
        assert!(a.bytes(Format::Mask) <= 3 << 20, "{}", a.bytes(Format::Mask));
        for c in cells.drain(..) {
            a.free(c);
        }
        assert_eq!(a.bytes(Format::Mask), 0);
        let mut loads = Vec::new();
        a.take_loads(&mut loads);
        let (new, gone) = (
            loads.iter().filter(|l| matches!(l, Load::New { .. })).count(),
            loads.iter().filter(|l| matches!(l, Load::Drop(_))).count(),
        );
        assert_eq!(new, gone);
    }

    #[test]
    fn after_forgetting_nothing_is_where_it_was() {
        let mut a = Atlas::default();
        let old = a.put(Format::Mask, [4, 4], &[1; 16], Rim::Clear).unwrap();
        let tex = a.look_up(old).unwrap().0;
        a.forget();
        assert_eq!(a.look_up(old), None);
        let new = a.put(Format::Mask, [4, 4], &[1; 16], Rim::Clear).unwrap();
        assert_ne!(a.look_up(new).unwrap().0, tex);
        let mut loads = Vec::new();
        a.take_loads(&mut loads);
        assert_eq!(loads[0], Load::Drop(tex));
        assert!(matches!(loads[1..], [Load::New { .. }, Load::Part { .. }]), "{loads:?}");
    }

    #[test]
    fn a_picture_larger_than_a_page_gets_one_of_its_own() {
        let mut a = Atlas::default();
        let c = a.put(Format::Image, [1500, 20], &vec![9; 1500 * 20 * 4], Rim::Same).unwrap();
        let (_, uv) = a.look_up(c).unwrap();
        assert!((uv[2] - 1501.0 / 1502.0).abs() < 1e-6);
        assert!(a.put(Format::Image, [2, 2], &[0; 3], Rim::Clear).is_none(), "wrong number of bytes");
    }

    #[test]
    fn the_rim_repeats_the_edge_or_stays_empty() {
        let b = with_rim([2, 1], &[5, 6], 1, Rim::Same);
        assert_eq!(b, [5, 5, 6, 6, 5, 5, 6, 6, 5, 5, 6, 6]);
        let b = with_rim([2, 1], &[5, 6], 1, Rim::Clear);
        assert_eq!(b, [0, 0, 0, 0, 0, 5, 6, 0, 0, 0, 0, 0]);
    }
}
