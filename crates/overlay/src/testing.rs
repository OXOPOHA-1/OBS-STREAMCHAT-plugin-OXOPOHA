//! Pictures of the window for somebody to look at, made by the tests that are left out usually:
//! `OUT=<folder> cargo test -p streamchat-overlay pictures -- --ignored`.

use std::path::PathBuf;

/// Saves pixels made for Windows as a file, in front of something as bright as a game.
pub fn save(name: &str, [w, h]: [u32; 2], pixels: &[u8]) {
    let game = [150.0, 130.0, 96.0];
    let behind = |p: &[u8], i: usize| {
        let left = 1.0 - f32::from(p[3]) / 255.0;
        (f32::from(p[i]) + game[i] * left).min(255.0) as u8
    };
    let bytes: Vec<u8> = pixels.chunks(4).flat_map(|p| [2, 1, 0].map(|i| behind(p, i))).collect();
    let file = PathBuf::from(std::env::var_os("OUT").unwrap()).join(format!("{name}.png"));
    let mut png = png::Encoder::new(std::fs::File::create(file).unwrap(), w, h);
    png.set_color(png::ColorType::Rgb);
    png.write_header().unwrap().write_image_data(&bytes).unwrap();
}
