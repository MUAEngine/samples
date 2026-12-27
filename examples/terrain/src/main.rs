// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `terrain` — procedural generation end to end.
//!
//! Generates a heightmap from fractal noise, builds a mesh from it, colours it
//! by elevation, renders it, and verifies the result. **No asset files are
//! involved**: the entire scene is a function of one 64-bit seed.
//!
//! This is what "programming-first" means for MUA Engine. The same seed
//! produces the same world on every machine, which is checked here rather than
//! assumed.
//!
//! Run with `make run-terrain`, or
//! `cargo run --release -p terrain -- --seed 1234`.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use mua_math::{Mat4, Vec3};
use mua_procgen::{mesh, noise::Fbm, Mesh};
use mua_rhi::{
    ClearValue, CullMode, Device, DrawCall, RhiError, TextureDesc, TextureFormat, TextureUsage,
    Vertex, Viewport,
};
use mua_rhi_cpu::{write_ppm, CpuDevice};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 400;
const BACKGROUND: [f32; 4] = [0.53, 0.70, 0.88, 1.0]; // sky
const AMPLITUDE: f32 = 7.0;

/// Which backend to render on.
///
/// Runtime selection from a ranked candidate list, with the choice and the
/// reason logged — ADR-0010's rule, at the one dynamic boundary the design
/// permits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    /// Pick the best available, falling back with an explanation.
    Auto,
    /// Force the software rasterizer.
    Cpu,
    /// Force OpenGL; fail rather than fall back.
    Gl,
}

struct Config {
    seed: u64,
    resolution: u32,
    out: PathBuf,
    backend: Backend,
}

fn parse_args() -> Config {
    let mut cfg = Config {
        seed: 0x00C0_FFEE,
        resolution: 96,
        out: PathBuf::from("out/terrain.ppm"),
        backend: Backend::Auto,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" | "-s" => {
                i += 1;
                cfg.seed = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(cfg.seed);
            }
            "--resolution" | "-r" => {
                i += 1;
                cfg.resolution = args
                    .get(i)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(cfg.resolution)
                    .clamp(4, 512);
            }
            "--out" | "-o" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    cfg.out = PathBuf::from(v);
                }
            }
            "--backend" | "-b" => {
                i += 1;
                cfg.backend = match args.get(i).map(String::as_str) {
                    Some("cpu") => Backend::Cpu,
                    Some("gl") => Backend::Gl,
                    Some("auto") | None => Backend::Auto,
                    Some(other) => {
                        eprintln!("terrain: unknown backend '{other}'. Use auto, cpu or gl.");
                        std::process::exit(2);
                    }
                };
            }
            "--help" | "-h" => {
                println!(
                    "terrain — MUA Engine procedural generation sample\n\n\
                     USAGE:\n  terrain [--seed N] [--resolution N] [--backend B] [--out PATH]\n\n\
                     OPTIONS:\n  \
                     -s, --seed N        world seed (default 0xC0FFEE)\n  \
                     -r, --resolution N  grid cells per side (default 96)\n  \
                     -b, --backend B     auto | cpu | gl   (default auto)\n  \
                     -o, --out PATH      output PPM path\n\n\
                     The entire scene is a pure function of the seed. The same\n\
                     seed produces the same world on any machine and any backend.\n"
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("terrain: unrecognized argument '{other}'. Try --help.");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    cfg
}

/// Colours a vertex by elevation: water, sand, grass, rock, snow.
///
/// A pure function of height, so it is as deterministic as the terrain itself.
fn color_for_height(y: f32) -> [u8; 4] {
    let t = (y / AMPLITUDE).clamp(-1.0, 1.0);
    let bands: [(f32, [u8; 3]); 5] = [
        (-1.00, [40, 90, 150]),   // deep water
        (-0.35, [195, 180, 130]), // sand
        (-0.10, [86, 130, 70]),   // grass
        (0.35, [110, 100, 92]),   // rock
        (0.70, [235, 238, 242]),  // snow
    ];
    for w in bands.windows(2) {
        let (lo_t, lo_c) = w[0];
        let (hi_t, hi_c) = w[1];
        if t <= hi_t {
            let f = ((t - lo_t) / (hi_t - lo_t)).clamp(0.0, 1.0);
            return [
                (f32::from(lo_c[0]) + (f32::from(hi_c[0]) - f32::from(lo_c[0])) * f) as u8,
                (f32::from(lo_c[1]) + (f32::from(hi_c[1]) - f32::from(lo_c[1])) * f) as u8,
                (f32::from(lo_c[2]) + (f32::from(hi_c[2]) - f32::from(lo_c[2])) * f) as u8,
                255,
            ];
        }
    }
    let c = bands[4].1;
    [c[0], c[1], c[2], 255]
}

/// Turns a generated mesh into RHI vertices.
fn to_vertices(m: &Mesh) -> Vec<Vertex> {
    m.positions
        .iter()
        .zip(m.normals.iter())
        .zip(m.uvs.iter())
        .map(|((&position, &normal), &uv)| Vertex {
            position,
            normal,
            uv,
            color: color_for_height(position.y),
        })
        .collect()
}

/// Largest horizontal distance from the origin to any vertex.
///
/// Used to place the camera, so the framing holds at any resolution rather
/// than being tuned for one.
fn half_extent(vertices: &[Vertex]) -> f32 {
    vertices.iter().map(|v| v.position.x.abs().max(v.position.z.abs())).fold(1.0_f32, f32::max)
}

fn render<D: Device>(
    device: &mut D,
    vertices: &[Vertex],
    indices: &[u32],
) -> Result<D::Texture, RhiError> {
    let mut color = device.create_texture(&TextureDesc {
        label: "terrain-color",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    })?;
    let mut depth = device.create_texture(&TextureDesc {
        label: "terrain-depth",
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

    // Frame the whole terrain: the grid spans +/- extent, so place the camera
    // outside it rather than at a fixed distance that only suits one
    // resolution.
    let extent = half_extent(vertices);
    let eye = Vec3::new(extent * 1.15, extent * 0.75, extent * 1.45);
    let aspect = WIDTH as f32 / HEIGHT as f32;
    let view = Mat4::look_at_rh(eye, Vec3::new(0.0, -AMPLITUDE * 0.15, 0.0), Vec3::Y);
    let proj = Mat4::perspective_rh(std::f32::consts::FRAC_PI_4, aspect, 0.5, extent * 8.0);
    let mvp = proj.mul_mat4(&view);

    device.draw_indexed(
        &mut color,
        Some(&mut depth),
        &DrawCall {
            vertices,
            indices,
            viewport: Viewport::full(WIDTH, HEIGHT),
            // Terrain is a single-sided surface viewed from above; drawing both
            // facings costs nothing here and avoids winding surprises.
            cull: CullMode::None,
        },
        &mvp,
    )?;

    device.finish_blocking()?;
    Ok(color)
}

/// Counts pixels that are not sky.
///
/// The sky reference is **sampled from the frame's top-left corner** rather
/// than computed from the clear colour, and compared with a tolerance.
///
/// Computing it was a bug: GL converts 0.70 to 178 and the software rasterizer
/// converts it to 179, so an exact comparison against a hardcoded value made
/// every sky pixel count as drawn, and the GL render reported 100% coverage
/// for an image that was visually identical to the CPU one. One unit in one
/// channel. A cross-backend check cannot assume either backend's rounding.
fn count_terrain_pixels(pixels: &[u8]) -> usize {
    const TOLERANCE: u8 = 4;
    let sky = [pixels[0], pixels[1], pixels[2]];
    pixels
        .chunks_exact(4)
        .filter(|p| {
            p[0].abs_diff(sky[0]) > TOLERANCE
                || p[1].abs_diff(sky[1]) > TOLERANCE
                || p[2].abs_diff(sky[2]) > TOLERANCE
        })
        .count()
}

fn verify(pixels: &[u8], mesh: &Mesh) -> Option<String> {
    if let Some(problem) = mesh.validate() {
        return Some(format!("generated mesh is malformed: {problem}"));
    }
    if pixels.len() < 4 {
        return Some("frame is empty".to_owned());
    }

    let drawn = count_terrain_pixels(pixels);
    if drawn == 0 {
        return Some("nothing was drawn: every pixel is still the sky colour".to_owned());
    }
    let ratio = drawn as f64 / (f64::from(WIDTH) * f64::from(HEIGHT));
    if !(0.15..0.95).contains(&ratio) {
        return Some(format!("terrain covers {:.1}% of the frame, expected 15-95%", ratio * 100.0));
    }

    // Terrain must be shaded, not flat: a surface lit by a directional light
    // produces many distinct luminances. A single value means normals or
    // lighting are not reaching the rasterizer.
    let sky = [pixels[0], pixels[1], pixels[2]];
    let shades: std::collections::HashSet<u8> = pixels
        .chunks_exact(4)
        .filter(|p| {
            p[0].abs_diff(sky[0]) > 4 || p[1].abs_diff(sky[1]) > 4 || p[2].abs_diff(sky[2]) > 4
        })
        .map(|p| ((u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3) as u8)
        .collect();
    if shades.len() < 20 {
        return Some(format!("only {} distinct luminances; the surface looks unlit", shades.len()));
    }

    // The elevation palette must actually be in use — more than one colour
    // family present means the heightmap has range.
    let bounds = mesh.bounds()?;
    if bounds.1.y - bounds.0.y < 1.0 {
        return Some(format!(
            "the heightmap is nearly flat: {:.2} of possible {:.2}",
            bounds.1.y - bounds.0.y,
            AMPLITUDE * 2.0
        ));
    }

    None
}

/// Renders on the chosen backend, falling back with a logged reason.
///
/// What a render produced.
struct Rendered {
    pixels: Vec<u8>,
    backend: &'static str,
    triangles: u64,
    detail: String,
    /// Time to create the device. Reported separately because EGL context
    /// creation is ~100 ms and has nothing to do with rendering cost — folding
    /// it into the frame time would make the GPU look slower than the software
    /// rasterizer, which would be a lie.
    setup: std::time::Duration,
    /// Time to submit, draw and read back.
    draw: std::time::Duration,
}

fn select_and_render(
    choice: Backend,
    vertices: &[Vertex],
    indices: &[u32],
    light: Vec3,
    ambient: f32,
) -> Result<Rendered, RhiError> {
    let cpu = |note: &str| -> Result<Rendered, RhiError> {
        if !note.is_empty() {
            println!("    note: {note}");
        }
        let t0 = Instant::now();
        let mut d = CpuDevice::new().with_light(light).with_ambient(ambient);
        let setup = t0.elapsed();
        let t1 = Instant::now();
        let color = render(&mut d, vertices, indices)?;
        let pixels = d.read_texture(&color)?;
        Ok(Rendered {
            pixels,
            backend: "cpu",
            triangles: d.triangles_submitted(),
            detail: "software rasterizer".to_owned(),
            setup,
            draw: t1.elapsed(),
        })
    };

    #[cfg(feature = "gl")]
    let gl = || -> Result<Rendered, RhiError> {
        let t0 = Instant::now();
        let mut d = mua_rhi_gl::GlDevice::new()?
            .with_light([light.x, light.y, light.z])
            .with_ambient(ambient);
        let setup = t0.elapsed();
        let detail = format!("{} — {}", d.renderer(), d.gl_version());
        let t1 = Instant::now();
        let color = render(&mut d, vertices, indices)?;
        let pixels = d.read_texture(&color)?;
        Ok(Rendered {
            pixels,
            backend: "gl",
            triangles: d.triangles_submitted(),
            detail,
            setup,
            draw: t1.elapsed(),
        })
    };

    match choice {
        Backend::Cpu => cpu(""),
        #[cfg(feature = "gl")]
        Backend::Gl => gl(),
        #[cfg(not(feature = "gl"))]
        Backend::Gl => Err(RhiError::Unsupported {
            operation: "the gl backend".to_owned(),
            backend: "this build",
        }),
        Backend::Auto => {
            // Ranked candidate list: gl first, cpu as the fallback that always
            // works. The reason for a fallback is logged, never silent.
            #[cfg(feature = "gl")]
            {
                match gl() {
                    Ok(r) => Ok(r),
                    Err(e) => cpu(&format!("gl unavailable, using cpu ({e})")),
                }
            }
            #[cfg(not(feature = "gl"))]
            cpu("built without the gl feature")
        }
    }
}

fn main() -> ExitCode {
    let cfg = parse_args();

    println!("MUA Engine — terrain");
    println!("  seed        0x{:X}", cfg.seed);
    println!("  resolution  {0}x{0} cells", cfg.resolution);
    println!("  target      {WIDTH}x{HEIGHT}");
    println!();

    // --- generate ---------------------------------------------------------
    let fbm = Fbm::new(cfg.seed).octaves(6).frequency(0.012).persistence(0.5).lacunarity(2.0);
    let gen_start = Instant::now();
    let mesh = mesh::terrain_grid(cfg.resolution, cfg.resolution, 1.0, &fbm, AMPLITUDE);
    let gen_time = gen_start.elapsed();

    let bounds = mesh.bounds().unwrap_or((Vec3::ZERO, Vec3::ZERO));
    println!("  generated");
    println!(
        "    {} vertices, {} triangles in {:.2?}",
        mesh.vertex_count(),
        mesh.triangle_count(),
        gen_time
    );
    println!("    elevation {:.2} to {:.2}", bounds.0.y, bounds.1.y);

    // Determinism is the whole claim; check it rather than asserting it.
    let again = mesh::terrain_grid(
        cfg.resolution,
        cfg.resolution,
        1.0,
        &Fbm::new(cfg.seed).octaves(6).frequency(0.012).persistence(0.5).lacunarity(2.0),
        AMPLITUDE,
    );
    if again.positions != mesh.positions {
        eprintln!("\n    FAILED: the same seed produced a different mesh");
        return ExitCode::FAILURE;
    }
    println!("    ok  regenerating from the same seed gave an identical mesh");

    // --- render -----------------------------------------------------------
    let vertices = to_vertices(&mesh);
    let light = Vec3::new(-0.5, -1.0, -0.35);
    let ambient = 0.35;

    // The one dynamic boundary: pick a backend once, log why, then everything
    // below is monomorphized per backend (ADR-0009).
    let result = match select_and_render(cfg.backend, &vertices, &mesh.indices, light, ambient) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("\nrender failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    let pixels = result.pixels;

    println!();
    println!("  rendered");
    println!("    backend {}  ({})", result.backend, result.detail);
    println!("    {} triangles submitted", result.triangles);
    println!("    device setup  {:>9.2?}", result.setup);
    println!("    draw+readback {:>9.2?}", result.draw);

    // --- verify -----------------------------------------------------------
    // Write the image BEFORE verifying: a failed check is exactly when you
    // most want to look at what was actually produced.
    if let Err(e) = write_ppm(&cfg.out, WIDTH, HEIGHT, &pixels) {
        eprintln!("\nfailed to write {}: {e}", cfg.out.display());
        return ExitCode::FAILURE;
    }

    println!();
    println!("  verification");
    if let Some(problem) = verify(&pixels, &mesh) {
        eprintln!("    FAILED: {problem}");
        eprintln!("    the frame was still written to {} — look at it", cfg.out.display());
        return ExitCode::FAILURE;
    }
    let drawn = count_terrain_pixels(&pixels);
    println!("    ok  the generated mesh is well formed");
    println!(
        "    ok  {drawn} pixels drawn ({:.1}% coverage)",
        drawn as f64 / (f64::from(WIDTH) * f64::from(HEIGHT)) * 100.0
    );
    println!("    ok  the surface is shaded, not flat");
    println!("    ok  the heightmap has real elevation range");

    println!();
    println!("  wrote {}", cfg.out.display());
    println!("  no asset files were read; the scene is a function of seed 0x{:X}", cfg.seed);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_palette_covers_its_range_without_panicking() {
        let mut seen = std::collections::HashSet::new();
        let mut y = -AMPLITUDE * 1.5;
        while y <= AMPLITUDE * 1.5 {
            let c = color_for_height(y);
            assert_eq!(c[3], 255, "colours must be opaque");
            seen.insert([c[0], c[1], c[2]]);
            y += 0.1;
        }
        assert!(seen.len() > 20, "the palette should vary with elevation, got {}", seen.len());
    }

    #[test]
    fn low_ground_is_bluer_than_high_ground() {
        let water = color_for_height(-AMPLITUDE);
        let peak = color_for_height(AMPLITUDE);
        assert!(water[2] > water[0], "deep ground should be blue-dominant: {water:?}");
        assert!(peak[0] > 180 && peak[1] > 180, "peaks should be pale: {peak:?}");
    }

    #[test]
    fn generation_is_deterministic_for_a_seed() {
        let make = || {
            let fbm = Fbm::new(7).octaves(6).frequency(0.012).persistence(0.5).lacunarity(2.0);
            mesh::terrain_grid(24, 24, 1.0, &fbm, AMPLITUDE)
        };
        let a = make();
        let b = make();
        assert_eq!(a.positions, b.positions, "the same seed must give the same mesh");
        assert_eq!(a.normals, b.normals);
        assert!(a.validate().is_none());
    }

    #[test]
    fn different_seeds_give_different_terrain() {
        let make = |seed: u64| {
            let fbm = Fbm::new(seed).octaves(6).frequency(0.012);
            mesh::terrain_grid(24, 24, 1.0, &fbm, AMPLITUDE)
        };
        assert_ne!(make(1).positions, make(2).positions, "seeds should produce different worlds");
    }

    #[test]
    fn camera_framing_scales_with_the_terrain() {
        let small = to_vertices(&mesh::terrain_grid(8, 8, 1.0, &Fbm::new(1), AMPLITUDE));
        let large = to_vertices(&mesh::terrain_grid(64, 64, 1.0, &Fbm::new(1), AMPLITUDE));
        assert!(
            half_extent(&large) > half_extent(&small),
            "framing must follow the terrain size, not a hardcoded distance"
        );
    }

    #[test]
    fn the_whole_pipeline_produces_a_verifiable_image() {
        let fbm = Fbm::new(0x00C0_FFEE).octaves(6).frequency(0.012);
        let m = mesh::terrain_grid(48, 48, 1.0, &fbm, AMPLITUDE);
        let vertices = to_vertices(&m);
        let mut device =
            CpuDevice::new().with_light(Vec3::new(-0.5, -1.0, -0.35)).with_ambient(0.35);
        let color = render(&mut device, &vertices, &m.indices).expect("render");
        let pixels = device.read_texture(&color).expect("readback");
        assert_eq!(verify(&pixels, &m), None, "the rendered frame failed verification");
    }

    #[test]
    fn verification_rejects_an_empty_frame() {
        let fbm = Fbm::new(1).octaves(4);
        let m = mesh::terrain_grid(8, 8, 1.0, &fbm, AMPLITUDE);
        let bg = [
            (BACKGROUND[0] * 255.0 + 0.5) as u8,
            (BACKGROUND[1] * 255.0 + 0.5) as u8,
            (BACKGROUND[2] * 255.0 + 0.5) as u8,
            255,
        ];
        let blank: Vec<u8> = std::iter::repeat_n(bg, (WIDTH * HEIGHT) as usize).flatten().collect();
        let problem = verify(&blank, &m).expect("an empty frame must be rejected");
        assert!(problem.contains("nothing was drawn"), "{problem}");
    }
}
