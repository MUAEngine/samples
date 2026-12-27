// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `sprites` — the 2D path, end to end.
//!
//! A sprite sheet, an animation playing on it, a HUD in bitmap text, and a
//! frame-time readout from the profiler — drawn with `mua-sprite`, submitted
//! through the RHI, and **verified pixel by pixel** rather than trusted.
//!
//! This is the sample that would have caught every one of the eight bugs
//! `mua-sprite`'s unit tests describe, and it exists because they are each
//! invisible until something is on screen: a quad wound backwards vanishes,
//! a Y flip applied twice looks fine until something is off-centre, and a
//! sprite index past the end of a sheet takes the process down.
//!
//! Run with `make run-sprites`.

use std::path::PathBuf;
use std::process::ExitCode;

use mua_profile as profile;
use mua_rhi::{
    ClearValue, CullMode, Device, DrawCall, RhiError, TextureDesc, TextureFilter, TextureFormat,
    TextureUsage, Viewport,
};
use mua_rhi_cpu::{write_ppm, CpuDevice};
use mua_sprite::{Animator, Atlas, Camera2d, Clip, Font, Playback, SpriteBatch};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
const BACKGROUND: [f32; 4] = [0.07, 0.08, 0.12, 1.0];

/// The sprite sheet, generated rather than loaded.
///
/// Four frames of a "character" — a body that shifts and a pair of legs that
/// alternate — in a 4×1 grid of 16×16 cells. Generated so the sample has no
/// binary asset to keep in step with the code, and because the *point* is the
/// batching and the animation rather than the art.
const CELL: u32 = 16;
const FRAMES: u32 = 4;

fn sheet_pixels() -> Vec<u8> {
    let width = (CELL * FRAMES) as usize;
    let height = CELL as usize;
    let mut pixels = vec![0_u8; width * height * 4];
    let mut put = |x: usize, y: usize, rgba: [u8; 4]| {
        if x < width && y < height {
            let at = (y * width + x) * 4;
            pixels[at..at + 4].copy_from_slice(&rgba);
        }
    };

    let body = [230, 200, 120, 255];
    let shirt = [70, 130, 220, 255];
    let legs = [40, 50, 70, 255];

    for frame in 0..FRAMES as usize {
        let ox = frame * CELL as usize;
        // A two-pixel bob, so the animation is visible in a still image.
        let bob = usize::from(frame % 2 == 1);

        for y in 2..6 {
            for x in 6..10 {
                put(ox + x, y + bob, body);
            }
        }
        for y in 6..11 {
            for x in 5..11 {
                put(ox + x, y + bob, shirt);
            }
        }
        // Legs alternate, which is the frame-to-frame difference the
        // verification looks for.
        // Frames 1 and 3 share a pose — the mid-stride of a four-frame walk
        // cycle, which is how a walk reads as a walk rather than a shuffle.
        let (left, right) = match frame {
            0 => (11, 13),
            2 => (13, 11),
            _ => (12, 12),
        };
        for y in 11..left {
            put(ox + 6, y + bob, legs);
            put(ox + 7, y + bob, legs);
        }
        for y in 11..right {
            put(ox + 9, y + bob, legs);
            put(ox + 8, y + bob, legs);
        }
    }
    pixels
}

/// Uploads texels into a new sampled texture with the given filter.
fn upload<D: Device>(
    device: &mut D,
    label: &'static str,
    width: u32,
    height: u32,
    pixels: &[u8],
    filter: TextureFilter,
) -> Result<D::Texture, RhiError> {
    let mut texture = device.create_texture(&TextureDesc {
        label,
        width,
        height,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::COPY_DST,
    })?;
    device.upload_texture(&mut texture, pixels)?;
    // Nearest, always, for both the sheet and the font: a pixel sprite or a
    // 5×7 glyph filtered linearly is a blur, and that is the single most
    // common mistake in a 2D renderer.
    device.set_texture_filter(&mut texture, filter)?;
    Ok(texture)
}

/// What one frame of the scene draws.
struct Scene {
    sheet: Atlas,
    font: Font,
    clip: Clip,
    animator: Animator,
}

impl Scene {
    fn new() -> Self {
        Self {
            sheet: Atlas::grid(CELL * FRAMES, CELL, CELL, CELL),
            font: Font::built_in(),
            clip: Clip::range("walk", 0, FRAMES as usize, 8.0).with_playback(Playback::Loop),
            animator: Animator::new(),
        }
    }

    /// Builds the sprite batch and the text batch for one frame.
    fn build(&mut self, dt: f32, frame_millis: f64) -> (SpriteBatch, SpriteBatch) {
        let _scope = profile::scope("sprites.build");
        let mut sprites = SpriteBatch::with_capacity(64);
        let mut text = SpriteBatch::with_capacity(256);

        // A row of the same character, each a few frames further through the
        // walk cycle, so one still image shows the whole animation.
        for step in 0..6 {
            let mut animator = self.animator.clone();
            let index = animator.advance(&self.clip, dt + step as f32 * 0.07).unwrap_or(0);
            sprites.sprite_index(
                &self.sheet,
                index,
                40.0 + step as f32 * 96.0,
                150.0,
                4.0,
                [255, 255, 255, 255],
            );
        }
        let index = self.animator.advance(&self.clip, dt).unwrap_or(0);
        profile::counter("sprites.frame_index").set(index as u64);

        // The HUD.
        text.text(&self.font, "MUA ENGINE", 16.0, 16.0, 4.0, [255, 255, 255, 255]);
        text.text(
            &self.font,
            "sprite batching, bitmap text, frame animation",
            16.0,
            56.0,
            2.0,
            [150, 200, 255, 255],
        );
        text.text(
            &self.font,
            &format!("frame {frame_millis:.2} ms\nquads {}\nclip  walk {index}/{FRAMES}", 6),
            16.0,
            268.0,
            2.0,
            [120, 230, 150, 255],
        );
        // Right-aligned, which is what `measure` is for — and what the obvious
        // multi-line implementation gets wrong.
        let label = "SCORE 0128700";
        let (width, _) = self.font.measure(label, 3.0);
        text.text(&self.font, label, WIDTH as f32 - width - 16.0, 16.0, 3.0, [255, 220, 80, 255]);

        (sprites, text)
    }
}

/// Renders one frame and returns the colour target.
fn render<D: Device>(
    device: &mut D,
    scene: &mut Scene,
    dt: f32,
    frame_millis: f64,
) -> Result<D::Texture, RhiError> {
    let _scope = profile::scope("sprites.render");
    let mut color = device.create_texture(&TextureDesc {
        label: "sprites-color",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    })?;
    device.clear(
        &mut color,
        ClearValue::Color {
            r: BACKGROUND[0],
            g: BACKGROUND[1],
            b: BACKGROUND[2],
            a: BACKGROUND[3],
        },
    )?;

    let sheet_texture = upload(
        device,
        "sprite-sheet",
        CELL * FRAMES,
        CELL,
        &sheet_pixels(),
        TextureFilter::Nearest,
    )?;
    let font = Font::built_in();
    let font_pixels = font.build_texture().expect("the built-in font draws itself");
    let font_texture = upload(
        device,
        "font",
        font.atlas().width(),
        font.atlas().height(),
        &font_pixels,
        TextureFilter::Nearest,
    )?;

    let (sprites, text) = scene.build(dt, frame_millis);
    let mvp = Camera2d::for_screen(WIDTH, HEIGHT).matrix();

    // No depth buffer: 2D draws in submission order, which is what "painter's
    // order" means and what every UI expects. Adding depth here would make the
    // HUD fight the sprites for no benefit.
    for (batch, texture) in [(&sprites, &sheet_texture), (&text, &font_texture)] {
        if batch.is_empty() {
            continue;
        }
        profile::counter("sprites.quads").add(batch.quad_count() as u64);
        device.draw_indexed_textured(
            &mut color,
            None,
            &DrawCall {
                vertices: batch.vertices(),
                indices: batch.indices(),
                viewport: Viewport::full(WIDTH, HEIGHT),
                // Back-face culling on, deliberately: a quad wound the wrong
                // way after the camera's Y flip would vanish, and this sample
                // is where that is supposed to be caught.
                cull: CullMode::Back,
            },
            &mvp,
            texture,
        )?;
    }

    device.finish_blocking()?;
    Ok(color)
}

fn background() -> [u8; 4] {
    [
        (BACKGROUND[0] * 255.0 + 0.5) as u8,
        (BACKGROUND[1] * 255.0 + 0.5) as u8,
        (BACKGROUND[2] * 255.0 + 0.5) as u8,
        255,
    ]
}

/// Checks the frame actually contains sprites and text.
fn verify(pixels: &[u8]) -> Option<String> {
    let expected = WIDTH as usize * HEIGHT as usize * 4;
    if pixels.len() != expected {
        return Some(format!("expected {expected} bytes, got {}", pixels.len()));
    }
    let bg = background();
    let at = |x: u32, y: u32| {
        let i = (y as usize * WIDTH as usize + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };

    let drawn: Vec<&[u8]> = pixels.chunks_exact(4).filter(|p| *p != bg).collect();
    if drawn.is_empty() {
        return Some(
            "nothing was drawn — a quad wound the wrong way vanishes exactly like this".to_owned(),
        );
    }

    // The character's shirt colour must appear: that is the sprite sheet
    // arriving through the atlas, the batch and the sampler.
    let shirt =
        drawn.iter().filter(|p| i32::from(p[2]) - i32::from(p[0]) > 60 && p[2] > 150).count();
    if shirt < 200 {
        return Some(format!(
            "the sprite sheet does not look drawn: {shirt} shirt-coloured pixels"
        ));
    }

    // Text is white, in the top-left, and thin — so the test is that the top
    // strip has white pixels *and* that they do not fill it.
    let mut white_in_title = 0;
    let mut title_pixels = 0;
    for y in 16..48 {
        for x in 16..420 {
            title_pixels += 1;
            let p = at(x, y);
            if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                white_in_title += 1;
            }
        }
    }
    if white_in_title < 100 {
        return Some(format!("no text in the title area: {white_in_title} white pixels"));
    }
    if white_in_title * 2 > title_pixels {
        return Some("the title area is mostly white — the glyphs are filled blocks".to_owned());
    }

    // Nearest filtering: every drawn pixel should be one of the sheet's or
    // font's exact colours, not a blend. Counting distinct colours is the
    // cheap version of that, and a linear filter multiplies it by a hundred.
    let distinct: std::collections::HashSet<[u8; 3]> =
        drawn.iter().map(|p| [p[0], p[1], p[2]]).collect();
    if distinct.len() > 24 {
        return Some(format!(
            "{} distinct colours — nearest filtering was not applied",
            distinct.len()
        ));
    }

    // The right-aligned score must not run off the edge.
    let rightmost = (0..WIDTH).rev().find(|x| (0..60).any(|y| at(*x, y) != bg)).unwrap_or(0);
    if rightmost >= WIDTH - 1 {
        return Some(
            "something in the top strip touches the right edge — the right-aligned text overflowed"
                .to_owned(),
        );
    }
    None
}

fn main() -> ExitCode {
    let out: PathBuf =
        std::env::args().nth(1).map_or_else(|| PathBuf::from("out/sprites.ppm"), PathBuf::from);

    profile::set_enabled(true);
    profile::begin_frame();

    println!("MUA Engine — sprites");
    let mut device = CpuDevice::new().with_ambient(1.0);
    println!(
        "  backend   {} (sampling: {})",
        device.kind().name(),
        device.capabilities().texture_sampling
    );
    println!("  target    {WIDTH}x{HEIGHT}");

    let mut scene = Scene::new();
    // A quarter of a second in, so the walk cycle is part way through rather
    // than on its first frame — a still of frame 0 would not prove animation.
    let color = match render(&mut device, &mut scene, 0.25, 0.0) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("\nrender failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    let pixels = match device.read_texture(&color) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("\nreadback failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    let report = profile::end_frame();
    println!(
        "  drew      {} quads in {} draw calls",
        report.counter("sprites.quads").unwrap_or(0),
        device.draw_calls()
    );
    print!("{}", report.summary(4));

    println!();
    println!("  verification");
    if let Some(problem) = verify(&pixels) {
        eprintln!("    FAILED: {problem}");
        return ExitCode::FAILURE;
    }
    println!("    ok  sprites and text are both on screen");
    println!("    ok  the glyphs are glyphs, not filled blocks");
    println!("    ok  nearest filtering kept the colours exact");
    println!("    ok  the right-aligned text stayed on screen");

    if let Err(e) = write_ppm(&out, WIDTH, HEIGHT, &pixels) {
        eprintln!("\nfailed to write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!();
    println!("  wrote {}", out.display());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(dt: f32) -> Vec<u8> {
        let mut device = CpuDevice::new().with_ambient(1.0);
        let mut scene = Scene::new();
        let color = render(&mut device, &mut scene, dt, 0.0).expect("render");
        device.read_texture(&color).expect("readback")
    }

    #[test]
    fn the_frame_renders_and_verifies() {
        assert_eq!(verify(&frame(0.25)), None);
    }

    #[test]
    fn the_animation_changes_what_is_drawn() {
        // A still of one frame proves the sheet is sampled. Two different
        // times proves the animator advances — and a clip that silently stuck
        // on frame 0 would pass every other check here.
        let a = frame(0.0);
        let b = frame(0.26);
        assert_ne!(a, b, "the walk cycle did not advance between frames");
        assert_eq!(verify(&b), None);
    }

    #[test]
    fn back_face_culling_does_not_eat_the_batch() {
        // The quad winding bug: everything vanishes, and only a rendered frame
        // shows it.
        let pixels = frame(0.25);
        let bg = background();
        let drawn = pixels.chunks_exact(4).filter(|p| *p != bg).count();
        assert!(drawn > 5_000, "only {drawn} pixels drawn — the batch was culled away");
    }

    #[test]
    fn the_sheet_is_four_distinct_frames() {
        // A generated sheet where two cells came out identical would make the
        // animation look half as long as it is.
        let pixels = sheet_pixels();
        let width = (CELL * FRAMES) as usize;
        let cell = |frame: usize| -> Vec<u8> {
            (0..CELL as usize)
                .flat_map(|y| {
                    let start = (y * width + frame * CELL as usize) * 4;
                    pixels[start..start + CELL as usize * 4].to_vec()
                })
                .collect()
        };
        let frames: Vec<Vec<u8>> = (0..FRAMES as usize).map(cell).collect();
        assert_ne!(frames[0], frames[1]);
        assert_ne!(frames[1], frames[2]);
        assert_eq!(frames[1], frames[3], "frames 1 and 3 are the same pose by design");
    }

    #[test]
    fn verification_rejects_an_empty_frame() {
        let blank: Vec<u8> =
            std::iter::repeat_n(background(), (WIDTH * HEIGHT) as usize).flatten().collect();
        let problem = verify(&blank).expect("an empty frame must be rejected");
        assert!(problem.contains("nothing was drawn"), "{problem}");
    }

    #[test]
    fn verification_rejects_a_frame_with_no_text() {
        // Sprites but no HUD: the case where the font texture failed to
        // upload, which otherwise looks like a perfectly good render.
        let mut device = CpuDevice::new().with_ambient(1.0);
        let mut scene = Scene::new();
        let color = {
            let mut color = device
                .create_texture(&TextureDesc {
                    label: "no-text",
                    width: WIDTH,
                    height: HEIGHT,
                    format: TextureFormat::Rgba8Unorm,
                    usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
                })
                .expect("target");
            device
                .clear(
                    &mut color,
                    ClearValue::Color {
                        r: BACKGROUND[0],
                        g: BACKGROUND[1],
                        b: BACKGROUND[2],
                        a: BACKGROUND[3],
                    },
                )
                .expect("clear");
            let sheet = upload(
                &mut device,
                "sheet",
                CELL * FRAMES,
                CELL,
                &sheet_pixels(),
                TextureFilter::Nearest,
            )
            .expect("sheet");
            let (sprites, _) = scene.build(0.25, 0.0);
            device
                .draw_indexed_textured(
                    &mut color,
                    None,
                    &DrawCall {
                        vertices: sprites.vertices(),
                        indices: sprites.indices(),
                        viewport: Viewport::full(WIDTH, HEIGHT),
                        cull: CullMode::Back,
                    },
                    &Camera2d::for_screen(WIDTH, HEIGHT).matrix(),
                    &sheet,
                )
                .expect("draw");
            color
        };
        let pixels = device.read_texture(&color).expect("readback");
        let problem = verify(&pixels).expect("a frame with no text must be rejected");
        assert!(problem.contains("text"), "{problem}");
    }

    #[test]
    fn the_font_and_the_sheet_use_separate_regions() {
        // Two atlases, two textures, two draws. Mixing them up draws the HUD
        // in sprite pixels, which looks like corruption.
        let scene = Scene::new();
        assert_eq!(scene.sheet.len(), FRAMES as usize);
        assert!(scene.font.atlas().len() > 90);
        assert_eq!(scene.sheet.region(0), Some(mua_sprite::Region::new(0, 0, CELL, CELL)));
    }
}
