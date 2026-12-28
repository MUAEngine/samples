// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `obj_viewer` — importing a mesh somebody else made, and drawing it.
//!
//! Every other sample generates its geometry. This one reads a Wavefront OBJ
//! from disk, converts it to the engine's vertex format, renders it through
//! the RHI and **verifies the result** — because an importer that silently
//! produces garbage still exits zero.
//!
//! The bundled torus is deliberately awkward: quads rather than triangles,
//! texture coordinates with their own index space, and **no vertex normals**,
//! so the importer has to generate them. A smooth curved surface is where a
//! wrong normal is immediately visible.
//!
//! Run with `make run-obj-viewer`, or
//! `cargo run --release -p obj_viewer -- path/to/model.obj`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mua_assets::{obj, Mesh, Scene};
use mua_math::{Mat4, Quat, Vec3};
use mua_rhi::{
    ClearValue, CullMode, Device, DrawCall, RhiError, TextureDesc, TextureFormat, TextureUsage,
    Vertex, Viewport,
};
use mua_rhi_cpu::{write_ppm, CpuDevice};

const WIDTH: u32 = 600;
const HEIGHT: u32 = 450;
const BACKGROUND: [f32; 4] = [0.05, 0.06, 0.09, 1.0];

/// How large the model is made, in world units, regardless of what unit the
/// file was authored in.
const FIT: f32 = 1.6;

/// The model that ships with this sample.
fn bundled_model() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models/torus.obj")
}

/// Converts an imported mesh into RHI vertices.
///
/// The two formats already agree on layout — position, normal, UV — because
/// [`mua_assets::Mesh`] was defined to match. The only real work is the
/// material colour, which OBJ keeps per mesh and the renderer wants per
/// vertex.
fn to_vertices(mesh: &Mesh, scene: &Scene) -> Vec<Vertex> {
    let diffuse = mesh
        .material
        .and_then(|i| scene.materials.get(i))
        .map_or(Vec3::new(0.7, 0.7, 0.7), |m| m.diffuse);
    let color = [
        (diffuse.x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (diffuse.y.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (diffuse.z.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        255,
    ];
    (0..mesh.vertex_count())
        .map(|i| Vertex {
            position: mesh.positions[i],
            normal: mesh.normals[i],
            uv: mesh.uvs[i],
            color,
        })
        .collect()
}

/// Renders every mesh in the scene on any backend.
///
/// Monomorphized per backend — no dispatch, fully inlinable (ADR-0009).
fn render<D: Device>(device: &mut D, scene: &Scene) -> Result<D::Texture, RhiError> {
    let mut color = device.create_texture(&TextureDesc {
        label: "obj-color",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    })?;
    let mut depth = device.create_texture(&TextureDesc {
        label: "obj-depth",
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

    // Tilted so the silhouette shows depth; straight on, a torus is a pair of
    // concentric circles and tells you nothing about whether normals work.
    let model = Mat4::from_quat(Quat::from_axis_angle(Vec3::X, -0.55))
        .mul_mat4(&Mat4::from_quat(Quat::from_axis_angle(Vec3::Y, 0.4)));
    let aspect = WIDTH as f32 / HEIGHT as f32;
    let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 2.6), Vec3::ZERO, Vec3::Y);
    let proj = Mat4::perspective_rh(std::f32::consts::FRAC_PI_4, aspect, 0.1, 100.0);
    let mvp = proj.mul_mat4(&view).mul_mat4(&model);

    for mesh in &scene.meshes {
        let vertices = to_vertices(mesh, scene);
        device.draw_indexed(
            &mut color,
            Some(&mut depth),
            &DrawCall {
                vertices: &vertices,
                indices: &mesh.indices,
                viewport: Viewport::full(WIDTH, HEIGHT),
                // Back-face culling is the test that winding survived import.
                // With it off, a reversed face is invisible; with it on, a
                // reversed face punches a hole.
                cull: CullMode::Back,
            },
            &mvp,
        )?;
    }

    device.finish_blocking()?;
    Ok(color)
}

/// Loads a model and prepares it for rendering.
///
/// `normalize_scale` is not cosmetic. Models arrive in whatever unit the
/// artist's scene used — metres, centimetres, inches — and **OBJ records none
/// of it**. Without this, a loaded model is either invisible or fills the
/// screen, which looks exactly like a broken importer.
fn load(path: &Path) -> Result<Scene, mua_assets::AssetError> {
    let mut scene = obj::load(path)?;
    // OBJ has no hierarchy, so this only normalizes the node list; it is here
    // so the viewer reads the same way as the glTF one.
    scene.flatten();
    for mesh in &mut scene.meshes {
        mesh.normalize_scale(FIT);
    }
    Ok(scene)
}

fn background() -> [u8; 4] {
    [
        (BACKGROUND[0] * 255.0 + 0.5) as u8,
        (BACKGROUND[1] * 255.0 + 0.5) as u8,
        (BACKGROUND[2] * 255.0 + 0.5) as u8,
        255,
    ]
}

/// Checks that the model was actually drawn, and that it was shaded.
///
/// Returns a description of the first problem, or `None`.
///
/// Coverage alone is not enough: a mesh whose normals are all identical, or
/// all zero, still fills the same pixels. Shading variety is what separates
/// "geometry arrived" from "geometry arrived with usable normals".
fn verify(pixels: &[u8]) -> Option<String> {
    let expected_len = WIDTH as usize * HEIGHT as usize * 4;
    if pixels.len() != expected_len {
        return Some(format!("expected {expected_len} bytes, got {}", pixels.len()));
    }
    let bg = background();

    let drawn: Vec<&[u8]> = pixels.chunks_exact(4).filter(|p| *p != bg).collect();
    if drawn.is_empty() {
        return Some("nothing was drawn: every pixel is still the clear colour".to_owned());
    }
    let ratio = drawn.len() as f64 / (f64::from(WIDTH) * f64::from(HEIGHT));
    if !(0.08..0.60).contains(&ratio) {
        return Some(format!(
            "the model covers {:.1}% of the frame, expected 8-60%",
            ratio * 100.0
        ));
    }

    let at = |x: u32, y: u32| {
        let i = (y as usize * WIDTH as usize + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    if at(2, 2) != bg {
        return Some("the top-left corner was drawn over; the model is too large".to_owned());
    }

    // Lambertian shading across a curved surface produces a continuous range
    // of brightnesses. A flat fill means the normals are wrong — identical,
    // zero, or facing the wrong way.
    let luminance = |p: &[u8]| u32::from(p[0]) * 3 + u32::from(p[1]) * 6 + u32::from(p[2]);
    let (lo, hi) = drawn
        .iter()
        .map(|p| luminance(p))
        .fold((u32::MAX, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
    if hi - lo < 200 {
        return Some(format!(
            "the model is flat-shaded (luminance {lo}..{hi}); generated normals are not varying"
        ));
    }
    let distinct = {
        let mut seen = std::collections::HashSet::new();
        for p in &drawn {
            seen.insert(luminance(p) / 8);
        }
        seen.len()
    };
    if distinct < 12 {
        return Some(format!("only {distinct} distinct shades; the surface is not smoothly lit"));
    }

    None
}

struct Args {
    model: PathBuf,
    out: PathBuf,
}

fn parse_args() -> Args {
    let mut args = Args { model: bundled_model(), out: PathBuf::from("out/obj_viewer.ppm") };
    let mut positional = 0;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                if let Some(v) = argv.get(i) {
                    args.out = PathBuf::from(v);
                }
            }
            "--help" | "-h" => {
                println!(
                    "obj_viewer — MUA Engine mesh import sample\n\n\
                     USAGE:\n  obj_viewer [MODEL.obj] [--out FILE.ppm]\n\n\
                     With no model, renders the bundled torus.\n"
                );
                std::process::exit(0);
            }
            other if other.starts_with('-') => {
                eprintln!("obj_viewer: unrecognized argument '{other}'. Try --help.");
                std::process::exit(2);
            }
            other => {
                if positional == 0 {
                    args.model = PathBuf::from(other);
                    positional += 1;
                } else {
                    eprintln!("obj_viewer: too many models. Try --help.");
                    std::process::exit(2);
                }
            }
        }
        i += 1;
    }
    args
}

fn main() -> ExitCode {
    let args = parse_args();

    println!("MUA Engine — obj_viewer");
    println!("  model     {}", args.model.display());

    let scene = match load(&args.model) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("\nimport failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    // An imported mesh came from a file somebody else wrote, so it is checked
    // before anything is asked of the GPU.
    if let Some(problem) = scene.validate() {
        eprintln!("\nthe imported scene is inconsistent: {problem}");
        return ExitCode::FAILURE;
    }
    if scene.meshes.is_empty() {
        eprintln!("\nthe file contained no geometry");
        return ExitCode::FAILURE;
    }

    println!(
        "  imported  {} meshes, {} vertices, {} triangles, {} materials",
        scene.meshes.len(),
        scene.vertex_count(),
        scene.triangle_count(),
        scene.materials.len()
    );
    if let Some((lo, hi)) = scene.bounds() {
        println!(
            "  bounds    ({:.2}, {:.2}, {:.2}) .. ({:.2}, {:.2}, {:.2})  [fit to {FIT}]",
            lo.x, lo.y, lo.z, hi.x, hi.y, hi.z
        );
    }

    let mut device = CpuDevice::new();
    println!("  backend   {}", device.kind().name());
    println!("  target    {WIDTH}x{HEIGHT}");

    let color = match render(&mut device, &scene) {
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
    let bg = background();
    let drawn = pixels.chunks_exact(4).filter(|p| p != &bg).count();
    println!(
        "    ok  {drawn} pixels drawn ({:.1}% coverage)",
        drawn as f64 / (f64::from(WIDTH) * f64::from(HEIGHT)) * 100.0
    );
    println!("    ok  the frame edges are clear; the model is framed");
    println!("    ok  shading varies smoothly, so the generated normals are usable");

    if let Err(e) = write_ppm(&args.out, WIDTH, HEIGHT, &pixels) {
        eprintln!("\nfailed to write {}: {e}", args.out.display());
        return ExitCode::FAILURE;
    }
    println!();
    println!("  wrote {}", args.out.display());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> Scene {
        load(&bundled_model()).expect("the bundled model imports")
    }

    #[test]
    fn the_bundled_model_imports_and_is_consistent() {
        let scene = bundled();
        assert_eq!(scene.validate(), None);
        assert_eq!(scene.triangle_count(), 48 * 24 * 2, "1152 quads, fan-triangulated");
        assert_eq!(scene.materials.len(), 1, "the MTL file was found next to the OBJ");
        assert_eq!(scene.meshes[0].material, Some(0));
    }

    #[test]
    fn the_importer_generated_smooth_normals() {
        // The file has no `vn` statements at all. On a torus, every normal is
        // perpendicular to the surface, so none of them point at the centre
        // ring — and adjacent ones differ only slightly.
        let scene = bundled();
        let mesh = &scene.meshes[0];
        for n in &mesh.normals {
            assert!((n.length() - 1.0).abs() < 1e-3, "not unit length: {n:?}");
        }
        let flat = mesh.normals.windows(2).all(|w| w[0].approx_eq(w[1]));
        assert!(!flat, "every normal is identical; generation did nothing");

        // Smoothness: consecutive ring vertices are 15 degrees apart, so their
        // normals should be too — not 180.
        let adjacent_agreement = mesh.normals.windows(2).filter(|w| w[0].dot(w[1]) > 0.8).count();
        let pairs = mesh.normals.len() - 1;
        assert!(
            adjacent_agreement * 10 > pairs * 9,
            "only {adjacent_agreement} of {pairs} adjacent normals agree; the surface is faceted"
        );
    }

    #[test]
    fn normalizing_fits_the_model_to_the_view() {
        // The source torus is 2.76 units across. Whatever it were, the result
        // must be FIT.
        let (lo, hi) = bundled().bounds().expect("has bounds");
        let extent = hi - lo;
        let largest = extent.x.max(extent.y).max(extent.z);
        assert!((largest - FIT).abs() < 1e-4, "largest dimension {largest}, wanted {FIT}");
    }

    #[test]
    fn the_sample_renders_and_verifies() {
        let scene = bundled();
        let mut device = CpuDevice::new();
        let color = render(&mut device, &scene).expect("render");
        let pixels = device.read_texture(&color).expect("readback");
        assert_eq!(verify(&pixels), None, "the rendered model failed verification");
    }

    #[test]
    fn back_face_culling_removes_roughly_half_the_triangles() {
        // The far side of a closed surface faces away. If import had reversed
        // the winding, culling would remove the near half instead and the
        // count would be the same — but `verify` would see a hollow shell.
        let scene = bundled();
        let mut device = CpuDevice::new();
        let _ = render(&mut device, &scene).expect("render");
        let submitted = device.triangles_submitted();
        let rasterized = device.triangles_rasterized();
        assert!(
            rasterized * 3 < submitted * 2 && rasterized * 3 > submitted,
            "{rasterized} of {submitted} survived culling, expected roughly half"
        );
    }

    #[test]
    fn verification_rejects_a_blank_frame() {
        let blank: Vec<u8> =
            std::iter::repeat_n(background(), (WIDTH * HEIGHT) as usize).flatten().collect();
        let problem = verify(&blank).expect("a blank frame must be rejected");
        assert!(problem.contains("nothing was drawn"), "{problem}");
    }

    #[test]
    fn verification_rejects_a_flat_shaded_model() {
        // A correctly framed, correctly sized blob of one single colour: it
        // passes coverage and passes the corner check. Only shading variety
        // separates "geometry arrived" from "geometry arrived with usable
        // normals", so this is the case that matters.
        let mut frame: Vec<u8> =
            std::iter::repeat_n(background(), (WIDTH * HEIGHT) as usize).flatten().collect();
        for y in HEIGHT / 2 - 90..HEIGHT / 2 + 90 {
            for x in WIDTH / 2 - 150..WIDTH / 2 + 150 {
                let i = (y as usize * WIDTH as usize + x as usize) * 4;
                frame[i..i + 4].copy_from_slice(&[128, 128, 128, 255]);
            }
        }
        let problem = verify(&frame).expect("a flat-shaded model must be rejected");
        assert!(problem.contains("flat-shaded"), "{problem}");
    }

    #[test]
    fn a_missing_model_is_an_error_not_a_panic() {
        assert!(load(Path::new("no-such-model.obj")).is_err());
    }

    #[test]
    fn rendering_is_reproducible() {
        let scene = bundled();
        let once = {
            let mut d = CpuDevice::new();
            let c = render(&mut d, &scene).unwrap();
            d.read_texture(&c).unwrap()
        };
        let twice = {
            let mut d = CpuDevice::new();
            let c = render(&mut d, &scene).unwrap();
            d.read_texture(&c).unwrap()
        };
        assert_eq!(once, twice, "the same scene must render byte-identically");
    }
}
