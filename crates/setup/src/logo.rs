// The mark of Stream Chat: three chats, one colour each, in one speech bubble. Drawn here, so
// that the window and the icon in the file come from one definition. The build script includes
// this file too: only `std` may be used.

const PLATE: [f32; 3] = [30.0, 33.0, 40.0];
const BUBBLE: [f32; 3] = [240.0, 246.0, 252.0];
const YOUTUBE: [f32; 3] = [255.0, 78.0, 69.0];
const TWITCH: [f32; 3] = [145.0, 82.0, 255.0];
const KICK: [f32; 3] = [52.0, 199.0, 20.0];

/// The colour at a point of the drawing, which is 16 units wide so that at 16 pixels every edge
/// falls between two pixels. `None`: outside.
fn at(x: f32, y: f32) -> Option<[f32; 3]> {
    if !rounded(x, y, [0.0, 0.0, 16.0, 16.0], 3.6) {
        return None;
    }
    let stripes = [(4.0, 11.0, YOUTUBE), (6.0, 11.0, TWITCH), (8.0, 9.0, KICK)];
    for (top, right, colour) in stripes {
        if rounded(x, y, [5.0, top, right, top + 1.0], 0.35) {
            return Some(colour);
        }
    }
    let tail = x >= 5.0 && y >= 9.5 && (y - 10.0) <= 3.0 - (x - 5.0);
    if rounded(x, y, [3.0, 3.0, 13.0, 10.0], 1.8) || tail {
        return Some(BUBBLE);
    }
    Some(PLATE)
}

/// Whether a point is inside a rectangle (left, top, right, bottom) with round corners.
fn rounded(x: f32, y: f32, [left, top, right, bottom]: [f32; 4], radius: f32) -> bool {
    let dx = (left + radius - x).max(x - (right - radius)).max(0.0);
    let dy = (top + radius - y).max(y - (bottom - radius)).max(0.0);
    dx * dx + dy * dy <= radius * radius
}

/// The mark as RGBA (colour not multiplied by alpha), `size` by `size` pixels.
pub fn render(size: usize) -> Vec<u8> {
    const SAMPLES: usize = 8;
    let unit = 16.0 / size as f32;
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut hits) = ([0.0f32; 3], 0.0f32);
            for sample in 0..SAMPLES * SAMPLES {
                let sx = (sample % SAMPLES) as f32 + 0.5;
                let sy = (sample / SAMPLES) as f32 + 0.5;
                let point = at((x as f32 + sx / SAMPLES as f32) * unit, (y as f32 + sy / SAMPLES as f32) * unit);
                if let Some(colour) = point {
                    hits += 1.0;
                    for (total, part) in sum.iter_mut().zip(colour) {
                        *total += part;
                    }
                }
            }
            out.extend(sum.map(|total| if hits > 0.0 { (total / hits).round() as u8 } else { 0 }));
            out.push((hits / (SAMPLES * SAMPLES) as f32 * 255.0).round() as u8);
        }
    }
    out
}

/// The mark as an `.ico` file with every size Windows asks for.
#[allow(dead_code)]
pub fn ico() -> Vec<u8> {
    const SIZES: [usize; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
    let images: Vec<Vec<u8>> = SIZES.iter().map(|&size| ico_image(size)).collect();
    let mut file = vec![0, 0, 1, 0];
    file.extend((SIZES.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * SIZES.len();
    for (&size, image) in SIZES.iter().zip(&images) {
        // A side of 0 means 256.
        file.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        file.extend((image.len() as u32).to_le_bytes());
        file.extend((offset as u32).to_le_bytes());
        offset += image.len();
    }
    file.extend(images.concat());
    file
}

/// One picture of the icon: a bitmap from the bottom row up, then an empty mask.
fn ico_image(size: usize) -> Vec<u8> {
    let rgba = render(size);
    let mut image = Vec::new();
    image.extend(40u32.to_le_bytes());
    image.extend((size as i32).to_le_bytes());
    // The height counts the picture and the mask together.
    image.extend((size as i32 * 2).to_le_bytes());
    image.extend([1, 0, 32, 0]);
    image.extend([0u8; 24]);
    for row in rgba.chunks_exact(size * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            image.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    image.resize(image.len() + size.div_ceil(32) * 4 * size, 0);
    image
}
