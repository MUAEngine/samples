// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `window` — the engine on a real screen.
//!
//! Opens a window, generates terrain from a seed, and renders it on the GPU
//! with a camera you can move. This is the first sample that is interactive
//! rather than a one-shot render.
//!
//! It is also where [goal G4] is actually tested: **the sample owns the loop.**
//! The engine never calls back into this file. It polls the window, steps a
//! fixed-timestep clock, and submits draws — all from code a user wrote.
//!
//! ```text
//! make run-window
//! make run-window ARGS="--seed 42 --frames 300"
//! ```
//!
//! | Input | Does |
//! |-------|------|
//! | arrow keys / WASD | orbit the camera |
//! | Q / E | move up and down |
//! | mouse wheel | zoom |
//! | R | regenerate with a new seed |
//! | Escape | quit |
//!
//! [goal G4]: https://github.com/MUAEngine/docs/blob/main/analysis/01-goals-and-non-goals.md

use std::process::ExitCode;
use std::time::{Duration, Instant};

use mua_core::{Time, TimeStep};
use mua_math::{Mat4, Vec2, Vec3};
use mua_platform::{display_available, Event, Key, Window, WindowDesc};
use mua_procgen::{mesh, noise::Fbm, Mesh};
use mua_rhi::{ClearValue, CullMode, DrawCall, Vertex, Viewport};
use mua_rhi_gl::GlDevice;

const AMPLITUDE: f32 = 7.0;
const SKY: [f32; 4] = [0.53, 0.70, 0.88, 1.0];

struct Config {
    seed: u64,
    resolution: u32,
    width: u32,
    height: u32,
    /// Run this many frames then exit. 0 means run until closed — which lets
    /// the same binary serve both interactive use and an automated check.
    frames: u32,
    /// Write the final frame here. Reads the GL default framebuffer, because
    /// an X11 screenshot of a direct-rendered window captures black.
    screenshot: Option<std::path::PathBuf>,
}

/// Reads the argument after `i`, if it parses.
///
/// A generic function rather than a closure: a closure infers one concrete
/// return type, and these options are several different types.
fn next<T: std::str::FromStr>(args: &[String], i: usize) -> Option<T> {
    args.get(i + 1).and_then(|v| v.parse().ok())
}

fn parse_args() -> Config {
    let mut cfg = Config {
        seed: 0x00C0_FFEE,
        resolution: 128,
        width: 1024,
        height: 640,
        frames: 0,
        screenshot: None,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" | "-s" => {
                cfg.seed = next(&args, i).unwrap_or(cfg.seed);
                i += 1;
            }
            "--resolution" | "-r" => {
                cfg.resolution = next::<u32>(&args, i).unwrap_or(cfg.resolution).clamp(8, 512);
                i += 1;
            }
            "--frames" | "-f" => {
                cfg.frames = next(&args, i).unwrap_or(0);
                i += 1;
            }
            "--width" => {
                cfg.width = next(&args, i).unwrap_or(cfg.width);
                i += 1;
            }
            "--height" => {
                cfg.height = next(&args, i).unwrap_or(cfg.height);
                i += 1;
            }
            "--screenshot" => {
                cfg.screenshot = args.get(i + 1).map(std::path::PathBuf::from);
                i += 1;
            }
            "--help" | "-h" => {
                println!(
                    "window — MUA Engine interactive sample\n\n\
                     USAGE:\n  window [--seed N] [--resolution N] [--frames N]\n\n\
                     --frames N runs N frames then exits, for automated checks.\n\
                     --screenshot PATH writes the final frame as a PPM.\n\
                     With no --frames it runs until the window is closed.\n\n\
                     CONTROLS:\n  \
                     arrows/WASD  orbit     Q/E  up and down\n  \
                     wheel        zoom      R    new seed      Esc  quit\n"
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("window: unrecognized argument '{other}'. Try --help.");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    cfg
}

/// An orbiting camera. Plain data plus a function, like everything else here.
struct Camera {
    yaw: f32,
    pitch: f32,
    distance: f32,
    height: f32,
}

impl Camera {
    fn new(extent: f32) -> Self {
        Self { yaw: 0.6, pitch: 0.55, distance: extent * 2.0, height: extent * 0.35 }
    }

    fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let horizontal = self.distance * self.pitch.cos();
        Vec3::new(horizontal * sy, self.height + self.distance * self.pitch.sin(), horizontal * cy)
    }

    fn view_projection(&self, width: u32, height: u32) -> Mat4 {
        let aspect = width as f32 / height.max(1) as f32;
        let view = Mat4::look_at_rh(self.eye(), Vec3::new(0.0, -AMPLITUDE * 0.2, 0.0), Vec3::Y);
        let proj = Mat4::perspective_rh(
            std::f32::consts::FRAC_PI_4,
            aspect,
            0.5,
            self.distance * 8.0 + 100.0,
        );
        proj.mul_mat4(&view)
    }
}

fn color_for_height(y: f32) -> [u8; 4] {
    let t = (y / AMPLITUDE).clamp(-1.0, 1.0);
    let bands: [(f32, [u8; 3]); 5] = [
        (-1.00, [40, 90, 150]),
        (-0.35, [195, 180, 130]),
        (-0.10, [86, 130, 70]),
        (0.35, [110, 100, 92]),
        (0.70, [235, 238, 242]),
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

fn build_world(seed: u64, resolution: u32) -> (Mesh, Vec<Vertex>) {
    let fbm = Fbm::new(seed).octaves(6).frequency(0.012).persistence(0.5).lacunarity(2.0);
    let m = mesh::terrain_grid(resolution, resolution, 1.0, &fbm, AMPLITUDE);
    let vertices = m
        .positions
        .iter()
        .zip(m.normals.iter())
        .map(|(&position, &normal)| Vertex {
            position,
            normal,
            uv: Vec2::ZERO,
            color: color_for_height(position.y),
        })
        .collect();
    (m, vertices)
}

/// Writes RGBA8 pixels as a binary PPM.
///
/// Duplicated from `mua-rhi-cpu` rather than depended on: this sample has no
/// other reason to link the software rasterizer, and twenty lines is cheaper
/// than a dependency that exists only for a debug convenience.
fn write_ppm(
    path: &std::path::Path,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    write!(out, "P6\n{width} {height}\n255\n")?;
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for texel in pixels.chunks_exact(4) {
        rgb.extend_from_slice(&texel[0..3]);
    }
    out.write_all(&rgb)?;
    out.flush()
}

/// Checks and writes a captured window framebuffer. Returns `false` on failure.
///
/// The check requires real colour variety rather than "not the clear colour".
/// An earlier version used the latter and passed on an all-black frame, because
/// black is also not sky — which is precisely the failure being looked for.
/// Prints frame-time percentiles.
fn report_frame_times(times: &mut [std::time::Duration], frames: u32) {
    times.sort_unstable();
    let n = times.len().max(1);
    let sum: Duration = times.iter().sum();
    println!();
    println!("  ran {frames} frames");
    if times.is_empty() {
        return;
    }
    println!("    mean  {:>9.3?}", sum / u32::try_from(n).unwrap_or(1));
    println!("    p50   {:>9.3?}", times[n / 2]);
    println!("    p99   {:>9.3?}", times[(n * 99 / 100).min(n - 1)]);
    println!("    max   {:>9.3?}", times[n - 1]);
}

/// Applies held-key camera motion for one simulation tick.
fn apply_input(camera: &mut Camera, held: &[Key], dt: f32, extent: f32) {
    for key in held {
        match key {
            Key::Left | Key::A => camera.yaw -= dt * 1.2,
            Key::Right | Key::D => camera.yaw += dt * 1.2,
            Key::Up | Key::W => camera.pitch = (camera.pitch + dt * 0.8).clamp(0.05, 1.5),
            Key::Down | Key::S => camera.pitch = (camera.pitch - dt * 0.8).clamp(0.05, 1.5),
            Key::Q => camera.height -= dt * extent * 0.4,
            Key::E => camera.height += dt * extent * 0.4,
            _ => {}
        }
    }
}

fn report_capture(
    path: &std::path::Path,
    result: Result<Vec<u8>, mua_rhi::RhiError>,
    w: u32,
    h: u32,
) -> bool {
    let pixels = match result {
        Ok(p) => p,
        Err(e) => {
            eprintln!("  could not read the window framebuffer: {e}");
            return false;
        }
    };

    println!();
    println!("  window framebuffer");
    let distinct: std::collections::HashSet<[u8; 3]> =
        pixels.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect();
    let black = pixels.chunks_exact(4).filter(|p| p[0] < 8 && p[1] < 8 && p[2] < 8).count();
    let total = (w as usize) * (h as usize);
    println!("    {} distinct colours, {black} black pixels of {total}", distinct.len());

    let _ = write_ppm(path, w, h, &pixels);
    if distinct.len() < 16 {
        eprintln!(
            "    FAILED: only {} distinct colours — the window is not rendering",
            distinct.len()
        );
        return false;
    }
    if black * 2 > total {
        eprintln!("    FAILED: over half the window is black");
        return false;
    }
    println!("    ok  wrote {}", path.display());
    true
}

/// What one run of the frame loop produced.
struct RunResult {
    /// The final frame's pixels, when `--screenshot` was given.
    captured: Option<Result<Vec<u8>, mua_rhi::RhiError>>,
    /// Frames completed.
    frames: u32,
    /// Per-frame wall-clock times.
    frame_times: Vec<Duration>,
    /// The window's size at exit, which may differ from its size at start.
    size: (u32, u32),
}

/// Runs the frame loop until the window closes or the frame budget is reached.
///
/// Returns the optional final-frame capture, the frame count, and per-frame
/// times. Separated from `main` only so each piece stays readable; the loop
/// itself is still driven by this sample, never by the engine.
#[allow(clippy::too_many_arguments)]
fn run_loop(
    window: &mut Window,
    device: &mut GlDevice,
    camera: &mut Camera,
    cfg: &Config,
    terrain: &mut Mesh,
    vertices: &mut Vec<Vertex>,
    seed: &mut u64,
    extent: f32,
) -> RunResult {
    let mut clock = Time::new(60);
    let (mut w, mut h) = window.size();
    let mut held: Vec<Key> = Vec::new();
    let mut frames = 0_u32;
    let mut frame_times: Vec<Duration> = Vec::new();
    let mut last = Instant::now();
    let mut running = true;
    let mut captured: Option<Result<Vec<u8>, mua_rhi::RhiError>> = None;

    // The sample owns this loop. The engine is called into; it never calls out.
    while running {
        let frame_start = Instant::now();

        for event in window.poll_events() {
            match event {
                Event::CloseRequested | Event::KeyDown(Key::Escape) => running = false,
                Event::Resized { width, height } => {
                    w = width;
                    h = height;
                }
                Event::KeyDown(Key::R) => {
                    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    let built = build_world(*seed, cfg.resolution);
                    *terrain = built.0;
                    *vertices = built.1;
                    println!("  reseeded to 0x{seed:X}");
                }
                Event::KeyDown(k) => {
                    if !held.contains(&k) {
                        held.push(k);
                    }
                }
                Event::KeyUp(k) => held.retain(|&x| x != k),
                Event::MouseWheel { delta } => {
                    camera.distance =
                        (camera.distance - delta * extent * 0.08).clamp(5.0, extent * 8.0);
                }
                _ => {}
            }
        }

        let real = last.elapsed();
        last = Instant::now();
        clock.advance(real);
        while clock.step() == TimeStep::Simulate {
            apply_input(camera, &held, clock.delta_seconds(), extent);
        }

        let mvp = camera.view_projection(w, h);
        let result = device.draw_to_window(
            w,
            h,
            Some(ClearValue::Color { r: SKY[0], g: SKY[1], b: SKY[2], a: SKY[3] }),
            &DrawCall {
                vertices,
                indices: &terrain.indices,
                viewport: Viewport::full(w, h),
                cull: CullMode::None,
            },
            &mvp,
        );
        if let Err(e) = result {
            eprintln!("\ndraw failed: {e}");
            break;
        }
        // Capture BEFORE presenting: after eglSwapBuffers the back buffer's
        // contents are undefined, so reading then returns black. That is what
        // the first version of this did, and it looked exactly like a renderer
        // that was drawing nothing.
        let last_frame = cfg.frames > 0 && frames + 1 >= cfg.frames;
        if last_frame {
            if let Some(path) = &cfg.screenshot {
                captured = Some(device.read_window(w, h));
                let _ = path;
            }
        }

        if let Err(e) = device.present() {
            eprintln!("\npresent failed: {e}");
            break;
        }

        frames += 1;
        frame_times.push(frame_start.elapsed());
        if cfg.frames > 0 && frames >= cfg.frames {
            running = false;
        }
    }

    RunResult { captured, frames, frame_times, size: (w, h) }
}

fn main() -> ExitCode {
    let cfg = parse_args();

    println!("MUA Engine — window");
    if !display_available() {
        eprintln!("\nNo display server. This sample needs a window.");
        eprintln!("Run `make run-terrain` for the offscreen version instead.");
        return ExitCode::FAILURE;
    }

    let mut window = match Window::new(&WindowDesc {
        title: "MUA Engine - procedural terrain",
        width: cfg.width,
        height: cfg.height,
    }) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("\n{e}");
            return ExitCode::FAILURE;
        }
    };

    let mut device = match GlDevice::with_window(window.raw_handle()) {
        Ok(d) => d.with_light([-0.5, -1.0, -0.35]).with_ambient(0.35),
        Err(e) => {
            eprintln!("\n{e}");
            return ExitCode::FAILURE;
        }
    };
    println!("  backend     {} — {}", device.renderer(), device.gl_version());

    let mut seed = cfg.seed;
    let (mut terrain, mut vertices) = build_world(seed, cfg.resolution);
    let extent = terrain.bounds().map_or(50.0, |(lo, hi)| (hi.x - lo.x) * 0.5);
    let mut camera = Camera::new(extent);

    println!("  seed        0x{seed:X}");
    println!(
        "  terrain     {} vertices, {} triangles",
        terrain.vertex_count(),
        terrain.triangle_count()
    );
    println!("  window      {}x{}", cfg.width, cfg.height);
    if cfg.frames > 0 {
        println!("  running {} frames then exiting", cfg.frames);
    } else {
        println!("  arrows/WASD orbit · Q/E height · wheel zoom · R reseed · Esc quit");
    }
    println!();

    let run = run_loop(
        &mut window,
        &mut device,
        &mut camera,
        &cfg,
        &mut terrain,
        &mut vertices,
        &mut seed,
        extent,
    );
    let (w, h) = run.size;

    if let (Some(path), Some(result)) = (&cfg.screenshot, run.captured) {
        if !report_capture(path, result, w, h) {
            return ExitCode::FAILURE;
        }
    }

    let mut frame_times = run.frame_times;
    report_frame_times(&mut frame_times, run.frames);
    if run.frames == 0 {
        eprintln!("    FAILED: no frames were rendered");
        return ExitCode::FAILURE;
    }
    println!("    {} triangles submitted over the run", device.triangles_submitted());
    ExitCode::SUCCESS
}
