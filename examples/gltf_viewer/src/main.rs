// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `gltf_viewer` — the whole asset path, end to end.
//!
//! A file on disk becomes a textured frame, through every piece in turn:
//!
//! ```text
//! mua-vfs      mount a content directory
//!   -> mua-asset   load, reference-count, record dependencies
//!   -> mua-assets  parse the glTF, decode the PNG
//!   -> mua-rhi     upload the texture, draw, read back
//!   -> verify      check the pixels, not the exit code
//! ```
//!
//! Every other sample tests one layer. This one exists because the layers were
//! each correct on their own and had never been asked to work together, which
//! is where the interesting failures live — and where the two earlier
//! integration bugs in this engine came from.
//!
//! Run with `make run-gltf-viewer`, or
//! `cargo run --release -p gltf_viewer -- models/sphere.glb`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mua_asset::{Assets, LoadContext, Loader};
use mua_assets::{gltf, image, obj, Scene, Texture};
use mua_math::{Mat4, Quat, Vec3};
use mua_render::{Material, MaterialBatch, Materials};
use mua_rhi::{
    ClearValue, CullMode, Device, DrawCall, RhiError, TextureDesc, TextureFormat, TextureUsage,
    Vertex, Viewport,
};
use mua_rhi_cpu::{write_ppm, CpuDevice};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;
const BACKGROUND: [f32; 4] = [0.05, 0.06, 0.09, 1.0];
const FIT: f32 = 1.7;

/// Loads a model, whatever format it is in.
///
/// The format is chosen by extension here, not by content, because that is
/// what a content pipeline does: a file named `.gltf` that is secretly an OBJ
/// is a mistake worth reporting, not working around.
///
/// It holds the VFS because a model's buffers and textures are siblings *in
/// the mounted content*, and resolving a sibling is something only whoever
/// mounted it can do.
struct ModelLoader<'a> {
    vfs: &'a mua_vfs::Vfs,
}

impl Loader for ModelLoader<'_> {
    type Output = Scene;

    fn load(&self, bytes: &[u8], context: &mut LoadContext) -> Result<Scene, String> {
        let path = context.path().to_owned();
        // Lowercased once, and compared as a string: `Path::extension` would be
        // case-sensitive, and `MODEL.GLTF` is a real thing that comes off a
        // Windows machine.
        let lower = path.to_ascii_lowercase();
        let extension = lower.rsplit('.').next().unwrap_or("");
        let mut scene = if extension == "obj" {
            let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
            obj::parse(text).map_err(|e| e.to_string())?
        } else if matches!(extension, "gltf" | "glb") {
            let (text, binary) = if bytes.starts_with(b"glTF") {
                split_glb(bytes)?
            } else {
                (std::str::from_utf8(bytes).map_err(|e| e.to_string())?.to_owned(), None)
            };
            // The buffers are read back through the VFS, not the filesystem.
            // A `.gltf` names its `.bin` as a sibling, and "sibling" means
            // inside the mounted content, which only the caller can resolve.
            let directory = context.directory().to_owned();
            let mut read = |uri: &str| {
                let resolved = if directory.is_empty() {
                    uri.to_owned()
                } else {
                    format!("{directory}/{uri}")
                };
                self.vfs
                    .read(&resolved)
                    .map_err(|e| mua_assets::AssetError::Io { detail: e.to_string() })
            };
            gltf::parse_with(&text, binary.as_deref(), &mut read).map_err(|e| e.to_string())?
        } else {
            return Err(format!("'{path}' is not a format this loader knows"));
        };

        // Every image the model names is a dependency: changing a texture must
        // reload the model that uses it, or the model keeps the old one.
        for image in &scene.images {
            if let mua_assets::ImageSource::Path(relative) = &image.source {
                context.depend(context.relative(relative.as_str()));
            }
        }

        // Flattened here, which is what a static viewer wants: the importer
        // keeps the hierarchy, and baking it is the caller's call. A renderer
        // with a scene does this per frame instead.
        scene.flatten();
        for mesh in &mut scene.meshes {
            mesh.normalize_scale(FIT);
        }
        if let Some(problem) = scene.validate() {
            return Err(problem);
        }
        Ok(scene)
    }
}

/// Splits a GLB into its JSON and BIN chunks.
///
/// `mua_assets::gltf::load` does this from a path; this sample reads through
/// the VFS instead, so it does the same from bytes.
fn split_glb(bytes: &[u8]) -> Result<(String, Option<Vec<u8>>), String> {
    let read_u32 = |at: usize| -> Option<u32> {
        let s = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let total = read_u32(8).ok_or("truncated GLB header")? as usize;
    let mut json_text = None;
    let mut binary = None;
    let mut at = 12;
    while at + 8 <= total.min(bytes.len()) {
        let length = read_u32(at).ok_or("truncated chunk")? as usize;
        let kind = read_u32(at + 4).ok_or("truncated chunk")?;
        let start = at + 8;
        let end = start.checked_add(length).ok_or("chunk length overflows")?;
        if end > bytes.len() {
            return Err("a GLB chunk runs past the end of the file".to_owned());
        }
        match kind {
            0x4E4F_534A => {
                json_text =
                    Some(String::from_utf8(bytes[start..end].to_vec()).map_err(|e| e.to_string())?);
            }
            0x004E_4942 => binary = Some(bytes[start..end].to_vec()),
            _ => {}
        }
        at = end + (4 - end % 4) % 4;
    }
    json_text.map(|t| (t, binary)).ok_or_else(|| "the GLB has no JSON chunk".to_owned())
}

/// Decodes an image file.
struct ImageLoader;

impl Loader for ImageLoader {
    type Output = Texture;

    fn load(&self, bytes: &[u8], _: &mut LoadContext) -> Result<Texture, String> {
        image::decode(bytes).map_err(|e| e.to_string())
    }
}

/// Everything loaded for one model.
#[derive(Debug)]
struct Loaded {
    scene: Scene,
    /// Every image the model names that decoded, by its index in
    /// `scene.images`.
    ///
    /// Every one, not the first: a model with a body texture and a glass
    /// texture used to render as whichever came first, because one texture
    /// per draw was all the RHI could bind.
    textures: Vec<(usize, Texture)>,
}

/// Loads a model and its first base-colour texture through the VFS.
fn load_everything(
    vfs: &mua_vfs::Vfs,
    models: &mut Assets<Scene>,
    images: &mut Assets<Texture>,
    path: &str,
) -> Result<Loaded, String> {
    let handle = models.load(vfs, &ModelLoader { vfs }, path).map_err(|e| e.to_string())?;
    let scene = models.get(&handle).ok_or("the model vanished")?.clone();

    // Every image a material names, decoded once. The material table uploads
    // each one once more and shares it between the materials that name it.
    let mut textures = Vec::new();
    let mut wanted: Vec<usize> = scene.materials.iter().filter_map(|m| m.diffuse_map).collect();
    wanted.sort_unstable();
    wanted.dedup();

    for index in wanted {
        let Some(image) = scene.images.get(index) else { continue };
        let decoded = match &image.source {
            mua_assets::ImageSource::Embedded(bytes) => match image::decode(bytes) {
                Ok(texture) => Some(texture),
                Err(e) => {
                    eprintln!("  warning: the embedded texture did not decode: {e}");
                    None
                }
            },
            mua_assets::ImageSource::Path(relative) => {
                let resolved = mua_vfs::join_relative(path, relative);
                match images.load(vfs, &ImageLoader, &resolved) {
                    Ok(image_handle) => images.get(&image_handle).cloned(),
                    Err(e) => {
                        eprintln!("  warning: '{resolved}' did not load: {e}");
                        None
                    }
                }
            }
        };
        if let Some(decoded) = decoded {
            textures.push((index, decoded));
        }
    }
    Ok(Loaded { scene, textures })
}

/// Renders the scene, with the texture bound if the backend can sample one.
fn render<D: Device>(device: &mut D, loaded: &Loaded) -> Result<(D::Texture, bool), RhiError> {
    let mut color = device.create_texture(&TextureDesc {
        label: "gltf-color",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    })?;
    let mut depth = device.create_texture(&TextureDesc {
        label: "gltf-depth",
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

    // The material table owns the GPU textures and shares them: two materials
    // naming one image upload it once.
    //
    // Uploaded only when the backend says it can sample. A backend that cannot
    // draws the model untextured and says so, rather than showing black.
    let can_sample = device.capabilities().texture_sampling;
    let mut materials = Materials::<D>::new();
    let mut uploaded = Vec::new();
    if can_sample {
        for (index, texture) in &loaded.textures {
            let id = materials.add_texture(
                device,
                "base-color",
                texture.width,
                texture.height,
                &texture.pixels,
            )?;
            uploaded.push((*index, id));
        }
    }

    // One material per material the file described, so a model with a body
    // texture and a glass texture gets both. The base colour is a uniform
    // rather than baked into the vertices, which is what lets two materials
    // share one mesh's geometry.
    let mut ids = Vec::with_capacity(loaded.scene.materials.len());
    for material in &loaded.scene.materials {
        let mut gpu = Material::colored([
            material.diffuse.x.clamp(0.0, 1.0),
            material.diffuse.y.clamp(0.0, 1.0),
            material.diffuse.z.clamp(0.0, 1.0),
            material.opacity.clamp(0.0, 1.0),
        ]);
        gpu.metallic = material.metallic;
        gpu.roughness = material.roughness;
        if let Some(texture) =
            material.diffuse_map.and_then(|i| uploaded.iter().find(|(j, _)| *j == i))
        {
            gpu = gpu.with_texture(texture.1);
        }
        ids.push(materials.add(gpu));
    }
    // The material a mesh gets when the file named none.
    let plain = materials.add(Material::default());

    let model = Mat4::from_quat(Quat::from_axis_angle(Vec3::Y, 0.6))
        .mul_mat4(&Mat4::from_quat(Quat::from_axis_angle(Vec3::X, -0.25)));
    let aspect = WIDTH as f32 / HEIGHT as f32;
    let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 2.6), Vec3::ZERO, Vec3::Y);
    let proj = Mat4::perspective_rh(std::f32::consts::FRAC_PI_4, aspect, 0.1, 100.0);
    let mvp = proj.mul_mat4(&view).mul_mat4(&model);

    // Gathered first, drawn second. The batch sorts by material, so the number
    // of texture binds follows the material count rather than the mesh count.
    let mut batch = MaterialBatch::new();
    for mesh in &loaded.scene.meshes {
        let id = mesh.material.and_then(|i| ids.get(i).copied()).unwrap_or(plain);
        let vertices: Vec<Vertex> = (0..mesh.vertex_count())
            .map(|i| Vertex {
                position: mesh.positions[i],
                normal: mesh.normals[i],
                uv: mesh.uvs[i],
                color: [255; 4],
            })
            .collect();
        batch.push(id, &vertices, &mesh.indices, &Mat4::IDENTITY);
    }
    batch.finish();

    for (id, span) in batch.groups() {
        let call = DrawCall {
            vertices: batch.vertices(),
            indices: &batch.indices()[span.clone()],
            viewport: Viewport::full(WIDTH, HEIGHT),
            cull: CullMode::Back,
        };
        device.draw_indexed_material(
            &mut color,
            Some(&mut depth),
            &call,
            &mvp,
            materials.texture_of(*id),
            &materials.params(*id),
        )?;
    }

    device.finish_blocking()?;
    Ok((color, !uploaded.is_empty()))
}

fn background() -> [u8; 4] {
    [
        (BACKGROUND[0] * 255.0 + 0.5) as u8,
        (BACKGROUND[1] * 255.0 + 0.5) as u8,
        (BACKGROUND[2] * 255.0 + 0.5) as u8,
        255,
    ]
}

/// Checks the frame, and checks that the **texture** is in it.
///
/// Coverage and shading would pass an untextured render of the same model,
/// which is exactly the failure this sample exists to catch: every layer
/// working and the texture quietly not arriving.
fn verify(pixels: &[u8], textured: bool) -> Option<String> {
    let expected = WIDTH as usize * HEIGHT as usize * 4;
    if pixels.len() != expected {
        return Some(format!("expected {expected} bytes, got {}", pixels.len()));
    }
    let bg = background();
    let drawn: Vec<&[u8]> = pixels.chunks_exact(4).filter(|p| *p != bg).collect();
    if drawn.is_empty() {
        return Some("nothing was drawn".to_owned());
    }
    let ratio = drawn.len() as f64 / (f64::from(WIDTH) * f64::from(HEIGHT));
    if !(0.05..0.80).contains(&ratio) {
        return Some(format!("the model covers {:.1}% of the frame", ratio * 100.0));
    }

    let luminance = |p: &[u8]| u32::from(p[0]) * 3 + u32::from(p[1]) * 6 + u32::from(p[2]);
    let (lo, hi) = drawn
        .iter()
        .map(|p| luminance(p))
        .fold((u32::MAX, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
    if hi - lo < 200 {
        return Some(format!("the model is flat-shaded (luminance {lo}..{hi})"));
    }

    if textured {
        // The checkerboard is brass and slate: both hues must be present, and
        // in quantity. An untextured render of this model is one hue.
        // In `i32`, not `u8`. The first version of this compared `p[0] > p[2] +
        // 24` on bytes, and 232 + 24 wrapped to 0 in release — so a grey pixel
        // counted as warm and an untextured render passed the texture check.
        // The test that was supposed to catch a missing texture was itself the
        // thing that was broken.
        let warm = |p: &[u8]| i32::from(p[0]) - i32::from(p[2]) > 24;
        let cool = |p: &[u8]| i32::from(p[2]) - i32::from(p[0]) > 8;
        let brass = drawn.iter().filter(|p| warm(p)).count();
        let slate = drawn.iter().filter(|p| cool(p)).count();
        if brass < 200 || slate < 200 {
            return Some(format!(
                "the texture does not look applied: {brass} warm and {slate} cool pixels"
            ));
        }
    }
    None
}

struct Args {
    model: String,
    out: PathBuf,
    content: PathBuf,
}

fn parse_args() -> Args {
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut args = Args {
        model: "models/sphere.glb".to_owned(),
        out: PathBuf::from("out/gltf_viewer.ppm"),
        content,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let mut positional = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                if let Some(v) = argv.get(i) {
                    args.out = PathBuf::from(v);
                }
            }
            "--content" | "-c" => {
                i += 1;
                if let Some(v) = argv.get(i) {
                    args.content = PathBuf::from(v);
                }
            }
            "--help" | "-h" => {
                println!(
                    "gltf_viewer — MUA Engine asset path sample\n\n\
                     USAGE:\n  gltf_viewer [MODEL] [--content DIR] [--out FILE.ppm]\n\n\
                     MODEL is a path *inside the content directory*, because the\n\
                     engine reads through a virtual filesystem rather than the\n\
                     real one. Default: models/sphere.glb\n"
                );
                std::process::exit(0);
            }
            other if other.starts_with('-') => {
                eprintln!("gltf_viewer: unrecognized argument '{other}'. Try --help.");
                std::process::exit(2);
            }
            other => {
                if positional == 0 {
                    other.clone_into(&mut args.model);
                    positional += 1;
                } else {
                    eprintln!("gltf_viewer: too many models. Try --help.");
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

    let mut vfs = mua_vfs::Vfs::new();
    vfs.mount_directory("", &args.content);

    println!("MUA Engine — gltf_viewer");
    println!("  content   {}", args.content.display());
    println!("  model     {}", args.model);

    let mut models: Assets<Scene> = Assets::new();
    let mut images: Assets<Texture> = Assets::new();
    let loaded = match load_everything(&vfs, &mut models, &mut images, &args.model) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("\nloading failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "  imported  {} meshes, {} vertices, {} triangles, {} materials, {} images",
        loaded.scene.meshes.len(),
        loaded.scene.vertex_count(),
        loaded.scene.triangle_count(),
        loaded.scene.materials.len(),
        loaded.scene.images.len()
    );
    if loaded.textures.is_empty() {
        println!("  textures  none");
    } else {
        for (index, t) in &loaded.textures {
            println!(
                "  texture   image {index}: {}x{}, {} bytes decoded",
                t.width,
                t.height,
                t.pixels.len()
            );
        }
    }

    let mut device = CpuDevice::new();
    println!(
        "  backend   {} (sampling: {})",
        device.kind().name(),
        device.capabilities().texture_sampling
    );
    println!("  target    {WIDTH}x{HEIGHT}");

    let (color, textured) = match render(&mut device, &loaded) {
        Ok(result) => result,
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
        "  submitted {} triangles, {} rasterized{}",
        device.triangles_submitted(),
        device.triangles_rasterized(),
        if textured { ", textured" } else { ", untextured" }
    );

    println!();
    println!("  verification");
    if let Some(problem) = verify(&pixels, textured) {
        eprintln!("    FAILED: {problem}");
        return ExitCode::FAILURE;
    }
    println!("    ok  the model is drawn and framed");
    println!("    ok  shading varies, so the normals survived import");
    if textured {
        println!("    ok  both texture colours are present, so sampling reached the frame");
    }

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

    fn content() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
    }

    fn vfs() -> mua_vfs::Vfs {
        let mut vfs = mua_vfs::Vfs::new();
        vfs.mount_directory("", content());
        vfs
    }

    fn load(path: &str) -> Loaded {
        let vfs = vfs();
        let mut models = Assets::new();
        let mut images = Assets::new();
        load_everything(&vfs, &mut models, &mut images, path)
            .unwrap_or_else(|e| panic!("{path} should load: {e}"))
    }

    #[test]
    fn the_bundled_glb_loads_with_its_embedded_texture() {
        let loaded = load("models/sphere.glb");
        assert_eq!(loaded.scene.triangle_count(), 1_600);
        assert_eq!(loaded.scene.materials.len(), 1);
        assert_eq!(loaded.textures.len(), 1, "the GLB carries its texture");
        let texture = &loaded.textures[0].1;
        assert_eq!((texture.width, texture.height), (64, 64));
    }

    #[test]
    fn the_gltf_and_the_glb_produce_the_same_model() {
        // One reads its buffer and texture from separate files through the VFS,
        // the other from chunks inside itself. If they disagreed, one of the
        // two paths would be wrong and only comparing them would show it.
        let from_glb = load("models/sphere.glb");
        let from_gltf = load("models/sphere.gltf");
        assert_eq!(from_glb.scene.meshes.len(), from_gltf.scene.meshes.len());
        assert_eq!(from_glb.scene.meshes[0].positions, from_gltf.scene.meshes[0].positions);
        assert_eq!(from_glb.scene.meshes[0].indices, from_gltf.scene.meshes[0].indices);

        let a = &from_glb.textures.first().expect("embedded").1;
        let b = &from_gltf.textures.first().expect("external").1;
        assert_eq!(a.pixels, b.pixels, "the same PNG, reached two ways");
    }

    #[test]
    fn the_obj_model_still_loads_through_the_same_path() {
        // One loader, several formats: the asset system does not know or care
        // which.
        let loaded = load("models/torus.obj");
        assert_eq!(loaded.scene.triangle_count(), 2_304);
        assert!(loaded.textures.is_empty(), "the torus has no texture");
    }

    #[test]
    fn the_scene_renders_and_the_texture_reaches_the_frame() {
        let loaded = load("models/sphere.glb");
        let mut device = CpuDevice::new();
        let (color, textured) = render(&mut device, &loaded).expect("render");
        assert!(textured, "the CPU backend can sample, so it should have");
        let pixels = device.read_texture(&color).expect("readback");
        assert_eq!(verify(&pixels, textured), None);
    }

    #[test]
    fn verification_catches_a_render_where_the_texture_did_not_arrive() {
        // The failure this sample exists for: every layer working and the
        // texture quietly missing. Rendering the same model untextured must
        // pass the geometry checks and fail the texture one.
        let mut loaded = load("models/sphere.glb");
        loaded.textures.clear();
        let mut device = CpuDevice::new();
        let (color, textured) = render(&mut device, &loaded).expect("render");
        assert!(!textured);
        let pixels = device.read_texture(&color).expect("readback");

        assert_eq!(verify(&pixels, false), None, "untextured, it is still a valid render");
        let problem = verify(&pixels, true).expect("but it must not pass as textured");
        assert!(problem.contains("texture"), "{problem}");
    }

    #[test]
    fn a_model_asked_for_twice_is_loaded_once() {
        let vfs = vfs();
        let mut models: Assets<Scene> = Assets::new();
        let mut images: Assets<Texture> = Assets::new();
        let _first = load_everything(&vfs, &mut models, &mut images, "models/sphere.glb").unwrap();
        let _second = load_everything(&vfs, &mut models, &mut images, "models/sphere.glb").unwrap();
        assert_eq!(models.len(), 1, "the store should hold one copy");
    }

    #[test]
    fn changing_a_texture_reloads_the_model_that_uses_it() {
        // The dependency chain, end to end: the .gltf names an external PNG, the
        // loader declares it, and overwriting the PNG through a mounted overlay
        // makes the *model* reload — not just the image.
        let mut vfs = vfs();
        let mut models: Assets<Scene> = Assets::new();
        let mut images: Assets<Texture> = Assets::new();
        let _loaded =
            load_everything(&vfs, &mut models, &mut images, "models/sphere.gltf").unwrap();

        assert!(
            models.reload_changed(&vfs, &ModelLoader { vfs: &vfs }).is_empty(),
            "nothing has changed yet"
        );

        // Mount an overlay and replace the texture in it, the way a mod or a
        // live-editing tool would.
        vfs.mount_memory("");
        let replacement = std::fs::read(content().join("models/checker.png")).expect("read");
        vfs.write("models/checker.png", replacement).expect("write");

        let changed = models.reload_changed(&vfs, &ModelLoader { vfs: &vfs });
        assert_eq!(changed.len(), 1, "the model should have reloaded: {changed:?}");
        assert_eq!(changed[0].path, "models/sphere.gltf");
        assert_eq!(changed[0].trigger, "models/checker.png", "and name the texture as the cause");
        assert_eq!(changed[0].error, None);
    }

    #[test]
    fn a_path_outside_the_content_directory_cannot_be_loaded() {
        // The VFS refuses it, so the asset system never sees it. This is the
        // property that makes loading a path from a save file or a mod manifest
        // safe.
        let vfs = vfs();
        let mut models: Assets<Scene> = Assets::new();
        let mut images: Assets<Texture> = Assets::new();
        for path in ["../Cargo.toml", "/etc/passwd", "models/../../Cargo.toml"] {
            assert!(
                load_everything(&vfs, &mut models, &mut images, path).is_err(),
                "{path} must not load"
            );
        }
    }

    #[test]
    fn an_unknown_extension_is_reported_rather_than_guessed_at() {
        let mut vfs = mua_vfs::Vfs::new();
        vfs.mount_memory("");
        vfs.write("thing.wat", b"not a model".to_vec()).expect("write");
        let mut models: Assets<Scene> = Assets::new();
        let mut images: Assets<Texture> = Assets::new();
        let e = load_everything(&vfs, &mut models, &mut images, "thing.wat").unwrap_err();
        assert!(e.contains("not a format"), "{e}");
    }

    #[test]
    fn rendering_is_reproducible() {
        let loaded = load("models/sphere.glb");
        let once = {
            let mut d = CpuDevice::new();
            let (c, _) = render(&mut d, &loaded).unwrap();
            d.read_texture(&c).unwrap()
        };
        let twice = {
            let mut d = CpuDevice::new();
            let (c, _) = render(&mut d, &loaded).unwrap();
            d.read_texture(&c).unwrap()
        };
        assert_eq!(once, twice);
    }
    #[test]
    fn a_model_with_two_materials_renders_with_both() {
        // The bug the material system was built for: this sample used to find
        // the *first* base-colour texture in a file and draw the whole model
        // with it, so a model with a body material and a glass material came
        // out as one of them.
        let mut loaded = load("models/torus.obj");
        assert_eq!(loaded.scene.meshes.len(), 1, "the fixture is one mesh");

        // Split it in two and give each half a loud, different colour.
        let whole = loaded.scene.meshes[0].clone();
        let half = (whole.indices.len() / 6) * 3;
        let mut left = whole.clone();
        left.indices.truncate(half);
        left.material = Some(0);
        let mut right = whole;
        right.indices.drain(..half);
        right.material = Some(1);
        loaded.scene.meshes = vec![left, right];

        let red = mua_assets::Material {
            name: "red".to_owned(),
            diffuse: Vec3::new(1.0, 0.0, 0.0),
            ..Default::default()
        };
        let blue = mua_assets::Material {
            name: "blue".to_owned(),
            diffuse: Vec3::new(0.0, 0.0, 1.0),
            ..Default::default()
        };
        loaded.scene.materials = vec![red, blue];

        let mut device = CpuDevice::new();
        let (color, _) = render(&mut device, &loaded).expect("render");
        let pixels = device.read_texture(&color).expect("readback");

        let reddish = pixels.chunks_exact(4).filter(|p| p[0] > 60 && p[2] < 20).count();
        let bluish = pixels.chunks_exact(4).filter(|p| p[2] > 60 && p[0] < 20).count();
        assert!(reddish > 200, "the red material drew: {reddish} pixels");
        assert!(bluish > 200, "the blue material drew: {bluish} pixels");
    }

    #[test]
    fn one_draw_per_material_however_many_meshes_there_are() {
        // What the batch buys: bind count follows the material count. Six
        // meshes sharing two materials is two draws, not six.
        let mut loaded = load("models/torus.obj");
        let whole = loaded.scene.meshes[0].clone();
        loaded.scene.meshes = (0..6)
            .map(|i| {
                let mut mesh = whole.clone();
                mesh.material = Some(i % 2);
                mesh
            })
            .collect();
        loaded.scene.materials = vec![
            mua_assets::Material { name: "a".to_owned(), ..Default::default() },
            mua_assets::Material { name: "b".to_owned(), ..Default::default() },
        ];

        let mut device = CpuDevice::new();
        let before = device.draw_calls();
        let _ = render(&mut device, &loaded).expect("render");
        assert_eq!(device.draw_calls() - before, 2, "two materials, two draws");
    }
}
