//! Draws what egui has laid out into a plain picture: triangles, each a colour or a piece of a
//! texture. A window as small as this one needs no graphics card, and an installer has to open
//! where the driver is broken or missing.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Mesh, Primitive, Vertex};
use egui::{Color32, Rect, TextureId, TexturesDelta};

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    /// `0x00RRGGBB`, row by row from the top.
    pub pixels: Vec<u32>,
    textures: HashMap<TextureId, Texture>,
}

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
}

/// Parts of a pixel positions are rounded to, so that triangles that share an edge agree on it.
const STEPS: f32 = 16.0;

impl Canvas {
    pub fn new() -> Self {
        Self { width: 0, height: 0, pixels: Vec::new(), textures: HashMap::new() }
    }

    pub fn paint(&mut self, size: [usize; 2], scale: f32, shapes: &[ClippedPrimitive], mut textures: TexturesDelta) {
        for (id, changes) in textures.set.drain() {
            for change in changes {
                self.set_texture(id, &change);
            }
        }
        [self.width, self.height] = size;
        self.pixels.clear();
        self.pixels.resize(self.width * self.height, 0);
        for shape in shapes {
            if let Primitive::Mesh(mesh) = &shape.primitive {
                self.mesh(mesh, shape.clip_rect, scale);
            }
        }
        for id in textures.free.drain() {
            self.textures.remove(&id);
        }
    }

    fn set_texture(&mut self, id: TextureId, change: &ImageDelta) {
        let ImageData::Color(image) = &change.image;
        match change.pos {
            None => {
                self.textures.insert(id, Texture { size: image.resolution(), pixels: image.pixels().to_vec() });
            }
            Some([left, top]) => {
                let Some(texture) = self.textures.get_mut(&id) else { return };
                for (row, line) in image.pixels().chunks_exact(image.resolution()[0].max(1)).enumerate() {
                    let start = (top + row) * texture.size[0] + left;
                    texture.pixels[start..start + line.len()].copy_from_slice(line);
                }
            }
        }
    }

    fn mesh(&mut self, mesh: &Mesh, clip: Rect, scale: f32) {
        let Some(texture) = self.textures.get(&mesh.texture_id) else { return };
        let limit = |value: f32, most: usize| (value * scale).round().clamp(0.0, most as f32) as i32;
        let clip = [
            limit(clip.min.x, self.width),
            limit(clip.min.y, self.height),
            limit(clip.max.x, self.width),
            limit(clip.max.y, self.height),
        ];
        for corners in mesh.indices.as_chunks::<3>().0 {
            let corners = [0, 1, 2].map(|at| mesh.vertices[corners[at] as usize]);
            triangle(&mut self.pixels, self.width, texture, corners, clip, scale);
        }
    }
}

fn triangle(pixels: &mut [u32], width: usize, texture: &Texture, mut corners: [Vertex; 3], clip: [i32; 4], scale: f32) {
    let place = |vertex: &Vertex| {
        ((vertex.pos.x * scale * STEPS).round() as i64, (vertex.pos.y * scale * STEPS).round() as i64)
    };
    let mut points = [place(&corners[0]), place(&corners[1]), place(&corners[2])];
    let mut area = cross(points[0], points[1], points[2]);
    if area == 0 {
        return;
    }
    if area < 0 {
        corners.swap(1, 2);
        points.swap(1, 2);
        area = -area;
    }
    let step = STEPS as i64;
    let low = |values: [i64; 3], from: i32| (values.into_iter().min().unwrap_or(0).div_euclid(step)).max(from.into());
    let high = |values: [i64; 3], to: i32| (values.into_iter().max().unwrap_or(0).div_euclid(step) + 1).min(to.into());
    let (left, right) = (low(points.map(|point| point.0), clip[0]), high(points.map(|point| point.0), clip[2]));
    let (top, bottom) = (low(points.map(|point| point.1), clip[1]), high(points.map(|point| point.1), clip[3]));

    // For each corner, the edge opposite to it. A pixel exactly on an edge belongs to the triangle
    // to the right of it or below, so that two neighbours never both paint it.
    let edges = [(points[1], points[2]), (points[2], points[0]), (points[0], points[1])];
    let first = edges.map(|(a, b)| i64::from(b.1 < a.1 || (b.1 == a.1 && b.0 > a.0)));

    let flat = corners[0].color == corners[1].color && corners[1].color == corners[2].color;
    let plain = corners.iter().all(|corner| corner.uv == egui::epaint::WHITE_UV);
    let colours = corners.map(|corner| corner.color.to_array().map(f32::from));
    for y in top..bottom {
        let centre = (left * step + step / 2, y * step + step / 2);
        let mut weights = [0, 1, 2].map(|at| cross(edges[at].0, edges[at].1, centre));
        let slope = edges.map(|(a, b)| -(b.1 - a.1) * step);
        let row = y as usize * width;
        for x in left..right {
            if (0..3).all(|at| weights[at] + first[at] > 0) {
                let part = weights.map(|weight| weight as f32 / area as f32);
                let mix = |values: [f32; 3]| values[0] * part[0] + values[1] * part[1] + values[2] * part[2];
                let mut colour = if flat {
                    colours[0]
                } else {
                    [0, 1, 2, 3].map(|channel| mix([colours[0][channel], colours[1][channel], colours[2][channel]]))
                };
                if !plain {
                    let texel =
                        texture.sample(mix(corners.map(|corner| corner.uv.x)), mix(corners.map(|corner| corner.uv.y)));
                    for (channel, factor) in colour.iter_mut().zip(texel) {
                        *channel *= factor / 255.0;
                    }
                }
                blend(&mut pixels[row + x as usize], colour);
            }
            for (weight, step) in weights.iter_mut().zip(slope) {
                *weight += step;
            }
        }
    }
}

fn cross(a: (i64, i64), b: (i64, i64), point: (i64, i64)) -> i64 {
    (b.0 - a.0) * (point.1 - a.1) - (b.1 - a.1) * (point.0 - a.0)
}

/// Lays a colour (already multiplied by its alpha) over a pixel.
fn blend(pixel: &mut u32, [red, green, blue, alpha]: [f32; 4]) {
    let rest = 1.0 - alpha / 255.0;
    let over = |colour: f32, shift: u32| {
        ((colour + ((*pixel >> shift) & 0xFF) as f32 * rest).round().clamp(0.0, 255.0) as u32) << shift
    };
    *pixel = over(red, 16) | over(green, 8) | over(blue, 0);
}

impl Texture {
    /// The colour at a place given as parts of the width and height, mixed from the four nearest.
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let [width, height] = self.size;
        let x = (u * width as f32 - 0.5).clamp(0.0, (width - 1) as f32);
        let y = (v * height as f32 - 0.5).clamp(0.0, (height - 1) as f32);
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
        let (across, down) = (x.fract(), y.fract());
        let at = |x: usize, y: usize| self.pixels[y * width + x].to_array().map(f32::from);
        let corners = [at(left, top), at(right, top), at(left, bottom), at(right, bottom)];
        [0, 1, 2, 3].map(|channel| {
            let upper = corners[0][channel] * (1.0 - across) + corners[1][channel] * across;
            let lower = corners[2][channel] * (1.0 - across) + corners[3][channel] * across;
            upper * (1.0 - down) + lower * down
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::ColorImage;
    use egui::{pos2, vec2};

    fn canvas(texture: ColorImage) -> (Canvas, TexturesDelta) {
        let mut textures = TexturesDelta::default();
        textures.push(TextureId::default(), ImageDelta::full(texture, egui::TextureOptions::LINEAR));
        (Canvas::new(), textures)
    }

    fn shape(mesh: Mesh, clip: Rect) -> ClippedPrimitive {
        ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) }
    }

    #[test]
    fn two_triangles_of_a_square_cover_every_pixel_once() {
        let (mut canvas, textures) = canvas(ColorImage::filled([1, 1], Color32::WHITE));
        let mut mesh = Mesh::default();
        // Half transparent: a pixel painted twice, or not at all, has another colour.
        mesh.add_colored_rect(
            Rect::from_min_size(pos2(1.0, 1.0), vec2(5.0, 4.0)),
            Color32::from_rgba_premultiplied(100, 0, 0, 128),
        );
        canvas.paint([16, 16], 2.0, &[shape(mesh, Rect::EVERYTHING)], textures);
        let red = canvas.pixels.iter().filter(|pixel| **pixel == 100 << 16).count();
        assert_eq!(red, 10 * 8);
        assert!(canvas.pixels.iter().all(|pixel| *pixel == 0 || *pixel == 100 << 16));
    }

    #[test]
    fn nothing_is_painted_outside_the_clip_or_the_picture() {
        let (mut canvas, textures) = canvas(ColorImage::filled([1, 1], Color32::WHITE));
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(Rect::from_min_size(pos2(-50.0, -50.0), vec2(500.0, 500.0)), Color32::WHITE);
        let clip = Rect::from_min_size(pos2(2.0, 3.0), vec2(100.0, 2.0));
        canvas.paint([8, 8], 1.0, &[shape(mesh, clip)], textures);
        let painted: Vec<usize> = (0..64).filter(|at| canvas.pixels[*at] != 0).collect();
        assert_eq!(painted, (3..5).flat_map(|y| (2..8).map(move |x| y * 8 + x)).collect::<Vec<_>>());
    }

    #[test]
    fn a_texture_drawn_at_its_own_size_keeps_its_pixels() {
        let colours: Vec<Color32> = (0..16).map(|at| Color32::from_rgb(at * 10, 255 - at * 10, at)).collect();
        let (mut canvas, textures) = canvas(ColorImage::new([4, 4], colours.clone()));
        let mut mesh = Mesh::default();
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        mesh.add_rect_with_uv(Rect::from_min_size(pos2(0.0, 0.0), vec2(4.0, 4.0)), whole, Color32::WHITE);
        canvas.paint([4, 4], 1.0, &[shape(mesh, Rect::EVERYTHING)], textures);
        let expected: Vec<u32> = colours.iter().map(|c| u32::from_be_bytes([0, c.r(), c.g(), c.b()])).collect();
        assert_eq!(canvas.pixels, expected);
    }
}
