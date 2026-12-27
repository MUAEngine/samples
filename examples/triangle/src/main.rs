// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `triangle` — the smallest thing that proves the render path works.
//!
//! Renders a gradient triangle to an offscreen target and writes it to a PPM.
//! Then it **verifies the result** rather than trusting it: a sample that draws
//! nothing still exits zero, so the check is the point.
//!
//! Generic over the backend, so the same code runs on any device
//! implementation. Run with `make run-triangle`.

use std::path::PathBuf;
use std::process::ExitCode;

use mua_math::{Mat4, Vec2, Vec3};
use mua_rhi::{
    ClearValue, CullMode, Device, DrawCall, RhiError, TextureDesc, TextureFormat, TextureUsage,
    Vertex, Viewport,
};
use mua_rhi_cpu::{write_ppm, CpuDevice};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;
const BACKGROUND: [f32; 4] = [0.05, 0.06, 0.09, 1.0];

/// Renders the scene on any backend, and returns the colour target.
///
/// Monomorphized per backend — no dispatch, fully inlinable (ADR-0009).
fn render<D: Device>(device: &mut D) -> Result<D::Texture, RhiError> {
    let mut color = device.create_texture(&TextureDesc {
        label: "triangle-color",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    })?;
    let mut depth = device.create_texture(&TextureDesc {
        label: "triangle-depth",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Depth32Float,
        usage: TextureUsage::RENDER_TARGET,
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
    device.clear(&mut depth, ClearValue::FAR)?;

    // Facing the camera, which looks down -Z.
    let n = Vec3::Z;
    let vertices = [
        Vertex {
            position: Vec3::new(0.0, 0.8, 0.0),
            normal: n,
            uv: Vec2::new(0.5, 0.0),
            color: [229, 72, 77, 255],
        },
        Vertex {
            position: Vec3::new(-0.8, -0.6, 0.0),
            normal: n,
            uv: Vec2::new(0.0, 1.0),
            color: [63, 185, 80, 255],
        },
        Vertex {
            position: Vec3::new(0.8, -0.6, 0.0),
            normal: n,
            uv: Vec2::new(1.0, 1.0),
            color: [88, 166, 255, 255],
        },
    ];

    let aspect = WIDTH as f32 / HEIGHT as f32;
    let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 2.5), Vec3::ZERO, Vec3::Y);
    let proj = Mat4::perspective_rh(std::f32::consts::FRAC_PI_4, aspect, 0.1, 100.0);
    let mvp = proj.mul_mat4(&view);

    device.draw_indexed(
        &mut color,
        Some(&mut depth),
        &DrawCall {
            vertices: &vertices,
            indices: &[0, 1, 2],
            viewport: Viewport::full(WIDTH, HEIGHT),
            cull: CullMode::None,
        },
        &mvp,
    )?;

    device.finish_blocking()?;
    Ok(color)
}

/// Checks that something was actually drawn, and that it looks right.
///
/// Returns a description of the first problem, or `None`.
fn verify(pixels: &[u8]) -> Option<String> {
    let expected_len = WIDTH as usize * HEIGHT as usize * 4;
    if pixels.len() != expected_len {
        return Some(format!("expected {expected_len} bytes, got {}", pixels.len()));
    }

    let bg = [
        (BACKGROUND[0] * 255.0 + 0.5) as u8,
        (BACKGROUND[1] * 255.0 + 0.5) as u8,
        (BACKGROUND[2] * 255.0 + 0.5) as u8,
        255,
    ];
    let drawn = pixels.chunks_exact(4).filter(|p| p != &bg).count();
    if drawn == 0 {
        return Some("nothing was drawn: every pixel is still the clear colour".to_owned());
    }

    let ratio = drawn as f64 / (f64::from(WIDTH) * f64::from(HEIGHT));
    if !(0.10..0.45).contains(&ratio) {
        return Some(format!(
            "the triangle covers {:.1}% of the frame, expected 10-45%",
            ratio * 100.0
        ));
    }

    // The centroid must be inside the triangle, and the top-left corner outside.
    let at = |x: u32, y: u32| {
        let i = (y as usize * WIDTH as usize + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    if at(WIDTH / 2, HEIGHT / 2) == bg {
        return Some("the centre of the frame is background; the triangle is misplaced".to_owned());
    }
    if at(2, 2) != bg {
        return Some("the top-left corner was drawn over; the triangle is too large".to_owned());
    }

    // Each vertex colour should dominate nearest its own vertex. Rather than
    // hardcoding sample coordinates — which depend on the projection and broke
    // the first time the camera moved — find where each channel actually peaks
    // and check that those locations are arranged correctly.
    let mut best = [(0_u8, 0_u32, 0_u32); 3]; // (value, x, y) per channel
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let p = at(x, y);
            if p == bg {
                continue;
            }
            for (c, slot) in best.iter_mut().enumerate() {
                // Dominance, not raw value: the reddest pixel is the one where
                // red most exceeds the other channels.
                let others = (u32::from(p[(c + 1) % 3]) + u32::from(p[(c + 2) % 3])) / 2;
                let dominance = u32::from(p[c]).saturating_sub(others) as u8;
                if dominance > slot.0 {
                    *slot = (dominance, x, y);
                }
            }
        }
    }

    let (red, green, blue) = (best[0], best[1], best[2]);
    if red.0 == 0 || green.0 == 0 || blue.0 == 0 {
        return Some(format!(
            "a vertex colour never dominated: red={red:?} green={green:?} blue={blue:?}"
        ));
    }
    // Red is the apex, so it must be above both others.
    if red.2 >= green.2 || red.2 >= blue.2 {
        return Some(format!(
            "the reddest pixel at y={} should be above the greenest (y={}) and bluest (y={})",
            red.2, green.2, blue.2
        ));
    }
    // Green is the lower-left vertex, blue the lower-right.
    if green.1 >= blue.1 {
        return Some(format!(
            "the greenest pixel at x={} should be left of the bluest (x={})",
            green.1, blue.1
        ));
    }

    None
}

fn main() -> ExitCode {
    let out: PathBuf =
        std::env::args().nth(1).map_or_else(|| PathBuf::from("out/triangle.ppm"), PathBuf::from);

    // Ambient 1.0 so the output is the interpolated vertex colour exactly,
    // which is what makes the per-corner checks below meaningful.
    let mut device = CpuDevice::new().with_ambient(1.0);

    println!("MUA Engine — triangle");
    println!("  backend   {}", device.kind().name());
    println!("  target    {WIDTH}x{HEIGHT}");

    let color = match render(&mut device) {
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

    println!(
        "  submitted {} triangles, {} rasterized",
        device.triangles_submitted(),
        device.triangles_rasterized()
    );

    println!();
    println!("  verification");
    if let Some(problem) = verify(&pixels) {
        eprintln!("    FAILED: {problem}");
        return ExitCode::FAILURE;
    }
    let bg = [
        (BACKGROUND[0] * 255.0 + 0.5) as u8,
        (BACKGROUND[1] * 255.0 + 0.5) as u8,
        (BACKGROUND[2] * 255.0 + 0.5) as u8,
        255,
    ];
    let drawn = pixels.chunks_exact(4).filter(|p| p != &bg).count();
    println!(
        "    ok  {drawn} pixels drawn ({:.1}% coverage)",
        drawn as f64 / (f64::from(WIDTH) * f64::from(HEIGHT)) * 100.0
    );
    println!("    ok  the triangle is centred and the corners are clear");
    println!("    ok  vertex colours dominate near their own corners");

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

    #[test]
    fn the_sample_renders_and_verifies() {
        let mut device = CpuDevice::new().with_ambient(1.0);
        let color = render(&mut device).expect("render");
        let pixels = device.read_texture(&color).expect("readback");
        assert_eq!(verify(&pixels), None, "the rendered triangle failed verification");
        assert_eq!(device.triangles_rasterized(), 1);
    }

    #[test]
    fn verification_rejects_a_blank_frame() {
        let bg = [
            (BACKGROUND[0] * 255.0 + 0.5) as u8,
            (BACKGROUND[1] * 255.0 + 0.5) as u8,
            (BACKGROUND[2] * 255.0 + 0.5) as u8,
            255,
        ];
        let blank: Vec<u8> = std::iter::repeat_n(bg, (WIDTH * HEIGHT) as usize).flatten().collect();
        let problem = verify(&blank).expect("a blank frame must be rejected");
        assert!(problem.contains("nothing was drawn"), "{problem}");
    }

    #[test]
    fn verification_rejects_a_wrong_sized_buffer() {
        assert!(verify(&[0; 16]).is_some());
    }

    #[test]
    fn rendering_is_reproducible() {
        let once = {
            let mut d = CpuDevice::new().with_ambient(1.0);
            let c = render(&mut d).unwrap();
            d.read_texture(&c).unwrap()
        };
        let twice = {
            let mut d = CpuDevice::new().with_ambient(1.0);
            let c = render(&mut d).unwrap();
            d.read_texture(&c).unwrap()
        };
        assert_eq!(once, twice, "the same scene must render byte-identically");
    }
}
