// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `articulated` — a hierarchy, animated, lowered, drawn.
//!
//! Rigid segmented characters: a torso with limbs hanging off it, animated by
//! **rotating parent nodes**, which is how a 1990s arcade shooter's enemies
//! worked and what this engine could not do a day ago. Plus billboards for the
//! muzzle flashes, which is the other half of that genre.
//!
//! ```text
//! Scene      a tree of nodes, animated by rotating parents
//!   → lower()        once per frame
//! SceneIr    flat draw items with world matrices
//!   → RHI
//! ```
//!
//! Run with `make run-articulated`.

use std::path::PathBuf;
use std::process::ExitCode;

use mua_math::{Mat4, Quat, Vec2, Vec3};
use mua_profile as profile;
use mua_rhi::{
    ClearValue, CullMode, Device, DrawCall, RhiError, TextureDesc, TextureFormat, TextureUsage,
    Vertex, Viewport,
};
use mua_rhi_cpu::{write_ppm, CpuDevice};
use mua_scene::{NodeId, Scene, SceneIr, Transform};
use mua_sprite::{BillboardBatch, CameraBasis, Facing};

const WIDTH: u32 = 800;
const HEIGHT: u32 = 450;
const BACKGROUND: [f32; 4] = [0.06, 0.07, 0.10, 1.0];

/// A box mesh, in local space, centred on its own origin.
///
/// The meshes are generated: the sample is about the hierarchy, not the art,
/// and a generated mesh cannot drift out of step with the code.
fn box_mesh(half: Vec3, color: [u8; 4]) -> (Vec<Vertex>, Vec<u32>) {
    let faces: [(Vec3, [Vec3; 4]); 6] = [
        (
            Vec3::Z,
            [
                Vec3::new(-1.0, -1.0, 1.0),
                Vec3::new(1.0, -1.0, 1.0),
                Vec3::new(1.0, 1.0, 1.0),
                Vec3::new(-1.0, 1.0, 1.0),
            ],
        ),
        (
            -Vec3::Z,
            [
                Vec3::new(1.0, -1.0, -1.0),
                Vec3::new(-1.0, -1.0, -1.0),
                Vec3::new(-1.0, 1.0, -1.0),
                Vec3::new(1.0, 1.0, -1.0),
            ],
        ),
        (
            Vec3::X,
            [
                Vec3::new(1.0, -1.0, 1.0),
                Vec3::new(1.0, -1.0, -1.0),
                Vec3::new(1.0, 1.0, -1.0),
                Vec3::new(1.0, 1.0, 1.0),
            ],
        ),
        (
            -Vec3::X,
            [
                Vec3::new(-1.0, -1.0, -1.0),
                Vec3::new(-1.0, -1.0, 1.0),
                Vec3::new(-1.0, 1.0, 1.0),
                Vec3::new(-1.0, 1.0, -1.0),
            ],
        ),
        (
            Vec3::Y,
            [
                Vec3::new(-1.0, 1.0, 1.0),
                Vec3::new(1.0, 1.0, 1.0),
                Vec3::new(1.0, 1.0, -1.0),
                Vec3::new(-1.0, 1.0, -1.0),
            ],
        ),
        (
            -Vec3::Y,
            [
                Vec3::new(-1.0, -1.0, -1.0),
                Vec3::new(1.0, -1.0, -1.0),
                Vec3::new(1.0, -1.0, 1.0),
                Vec3::new(-1.0, -1.0, 1.0),
            ],
        ),
    ];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (normal, corners) in faces {
        let base = vertices.len() as u32;
        for corner in corners {
            vertices.push(Vertex {
                position: Vec3::new(corner.x * half.x, corner.y * half.y, corner.z * half.z),
                normal,
                uv: Vec2::ZERO,
                color,
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

/// The parts a figure is made of.
struct Parts {
    meshes: Vec<(Vec<Vertex>, Vec<u32>)>,
}

impl Parts {
    const TORSO: usize = 0;
    const HEAD: usize = 1;
    const LIMB: usize = 2;

    fn new() -> Self {
        Self {
            meshes: vec![
                box_mesh(Vec3::new(0.30, 0.42, 0.18), [70, 130, 220, 255]),
                box_mesh(Vec3::new(0.17, 0.19, 0.17), [230, 200, 150, 255]),
                box_mesh(Vec3::new(0.10, 0.34, 0.10), [60, 70, 95, 255]),
            ],
        }
    }
}

/// One figure's joints, so the animation can reach them by name-free handles.
struct Figure {
    root: NodeId,
    shoulders: [NodeId; 2],
    hips: [NodeId; 2],
    gun_tip: NodeId,
}

/// Builds one figure: a torso with a head, two arms and two legs.
///
/// Every limb hangs **from its joint**, so rotating the joint swings the limb
/// — which is the entire point. A limb whose mesh is centred on the body would
/// pivot about its middle and look like it is being stirred.
fn add_figure(scene: &mut Scene, name: &str, at: Vec3) -> Figure {
    let root = scene.add_root(name, Transform::from_translation(at));

    let torso = scene.add_child(root, "torso", Transform::IDENTITY).expect("root");
    scene.node_mut(torso).expect("alive").meshes = vec![Parts::TORSO];

    let head = scene
        .add_child(torso, "head", Transform::from_translation(Vec3::new(0.0, 0.62, 0.0)))
        .expect("torso");
    scene.node_mut(head).expect("alive").meshes = vec![Parts::HEAD];

    let mut shoulders = [NodeId::NONE; 2];
    for (i, side) in [-1.0_f32, 1.0].into_iter().enumerate() {
        // The joint is at the shoulder; the limb hangs below it.
        let joint = scene
            .add_child(
                torso,
                if side < 0.0 { "shoulder.left" } else { "shoulder.right" },
                Transform::from_translation(Vec3::new(side * 0.42, 0.30, 0.0)),
            )
            .expect("torso");
        let limb = scene
            .add_child(joint, "arm", Transform::from_translation(Vec3::new(0.0, -0.34, 0.0)))
            .expect("joint");
        scene.node_mut(limb).expect("alive").meshes = vec![Parts::LIMB];
        shoulders[i] = joint;
    }

    let mut hips = [NodeId::NONE; 2];
    for (i, side) in [-1.0_f32, 1.0].into_iter().enumerate() {
        let joint = scene
            .add_child(
                torso,
                if side < 0.0 { "hip.left" } else { "hip.right" },
                Transform::from_translation(Vec3::new(side * 0.16, -0.44, 0.0)),
            )
            .expect("torso");
        let limb = scene
            .add_child(joint, "leg", Transform::from_translation(Vec3::new(0.0, -0.34, 0.0)))
            .expect("joint");
        scene.node_mut(limb).expect("alive").meshes = vec![Parts::LIMB];
        hips[i] = joint;
    }

    // An empty node at the end of the right arm: no mesh, used only as a place
    // to put a muzzle flash. A node that draws nothing is still worth having,
    // which is what an attachment point *is*.
    let gun_tip = scene
        .add_child(
            shoulders[1],
            "gun.tip",
            Transform::from_translation(Vec3::new(0.0, -0.74, 0.22)),
        )
        .expect("shoulder");

    Figure { root, shoulders, hips, gun_tip }
}

/// Swings the limbs. Rotating joints, not moving vertices.
fn animate(scene: &mut Scene, figures: &[Figure], time: f32) {
    let _scope = profile::scope("articulated.animate");
    for (i, figure) in figures.iter().enumerate() {
        let phase = time * 3.0 + i as f32 * 0.7;
        let swing = phase.sin() * 0.7;

        // Opposite arms and legs, which is what makes a walk read as a walk.
        for (side, joint) in figure.shoulders.iter().enumerate() {
            let sign = if side == 0 { 1.0 } else { -1.0 };
            if let Some(node) = scene.node_mut(*joint) {
                node.local = node.local.with_rotation(Quat::from_axis_angle(Vec3::X, swing * sign));
            }
        }
        for (side, joint) in figure.hips.iter().enumerate() {
            let sign = if side == 0 { -1.0 } else { 1.0 };
            if let Some(node) = scene.node_mut(*joint) {
                node.local = node.local.with_rotation(Quat::from_axis_angle(Vec3::X, swing * sign));
            }
        }
        // And the whole figure turns, so the hierarchy is carrying everything.
        if let Some(node) = scene.node_mut(figure.root) {
            node.local = node.local.with_rotation(Quat::from_axis_angle(Vec3::Y, phase * 0.3));
        }
    }
}

fn camera() -> (Mat4, Vec3) {
    let eye = Vec3::new(0.0, 1.6, 6.2);
    let view = Mat4::look_at_rh(eye, Vec3::new(0.0, 0.5, 0.0), Vec3::Y);
    let proj =
        Mat4::perspective_rh(std::f32::consts::FRAC_PI_4, WIDTH as f32 / HEIGHT as f32, 0.1, 100.0);
    (proj.mul_mat4(&view), eye)
}

/// Draws the lowered scene and the billboards.
fn render<D: Device>(
    device: &mut D,
    ir: &SceneIr,
    parts: &Parts,
    flashes: &BillboardBatch,
) -> Result<D::Texture, RhiError> {
    let _scope = profile::scope("articulated.render");
    let mut color = device.create_texture(&TextureDesc {
        label: "articulated-color",
        width: WIDTH,
        height: HEIGHT,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    })?;
    let mut depth = device.create_texture(&TextureDesc {
        label: "articulated-depth",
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

    let (view_projection, _) = camera();

    // One draw per item. This is the measurement that decides whether
    // instancing is worth building: see the sample's output.
    for item in ir.items() {
        let Some((vertices, indices)) = parts.meshes.get(item.mesh) else {
            continue;
        };
        let mvp = view_projection.mul_mat4(&item.transform);
        device.draw_indexed(
            &mut color,
            Some(&mut depth),
            &DrawCall {
                vertices,
                indices,
                viewport: Viewport::full(WIDTH, HEIGHT),
                cull: CullMode::Back,
            },
            &mvp,
        )?;
        profile::counter("articulated.draws").add(1);
    }

    if !flashes.is_empty() {
        // Billboards are already in world space, so the matrix is the plain
        // view-projection — not an MVP with a model in it.
        device.draw_indexed(
            &mut color,
            Some(&mut depth),
            &DrawCall {
                vertices: flashes.vertices(),
                indices: flashes.indices(),
                viewport: Viewport::full(WIDTH, HEIGHT),
                // Back-face culling stays on for the billboards too: they are
                // wound to face the camera, so a winding mistake shows up here
                // as a missing flash rather than hiding behind `None`.
                cull: CullMode::Back,
            },
            &view_projection,
        )?;
        profile::counter("articulated.draws").add(1);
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

/// Checks the figures and the flashes are actually on screen.
fn verify(pixels: &[u8], expect_flashes: bool) -> Option<String> {
    let expected = WIDTH as usize * HEIGHT as usize * 4;
    if pixels.len() != expected {
        return Some(format!("expected {expected} bytes, got {}", pixels.len()));
    }
    let bg = background();
    let drawn: Vec<&[u8]> = pixels.chunks_exact(4).filter(|p| *p != bg).collect();
    if drawn.is_empty() {
        return Some("nothing was drawn".to_owned());
    }

    // Each part has its own colour, so their presence proves the hierarchy
    // placed every piece rather than drawing one on top of the others.
    let torso = drawn.iter().filter(|p| i32::from(p[2]) - i32::from(p[0]) > 60).count();
    let head =
        drawn.iter().filter(|p| p[0] > 120 && i32::from(p[0]) - i32::from(p[2]) > 30).count();
    if torso < 500 {
        return Some(format!("the torsos are missing: {torso} blue pixels"));
    }
    if head < 200 {
        return Some(format!("the heads are missing: {head} warm pixels"));
    }

    if expect_flashes {
        // By **hue**, not brightness: everything here is lit, so a brightness
        // threshold would be a threshold on the lighting rather than on the
        // flash. The ratio survives being multiplied by a shade factor, which
        // is exactly what Lambert does to it.
        //
        // The flash is saturated orange — blue well under half of red — and
        // the only other warm thing, a head, is pale enough to fail that.
        let flash =
            drawn.iter().filter(|p| p[0] > 60 && u32::from(p[2]) * 5 < u32::from(p[0]) * 2).count();
        if flash < 40 {
            return Some(format!("the muzzle flashes did not render: {flash} pixels"));
        }
    }
    None
}

/// Measures how lowering scales with scene size.
///
/// The scene side only. The rendering side's answer depends on the backend — a
/// software rasterizer costs per pixel and a GPU costs per draw call — so this
/// measures what the sample can honestly measure and says so.
fn report_scaling(time: f32) {
    println!();
    println!("  scaling (lowering only)");
    for count in [5_usize, 50, 500] {
        let mut big = Scene::new();
        let crowd: Vec<Figure> = (0..count)
            .map(|i| {
                let x = (i % 32) as f32 * 1.5;
                let z = (i / 32) as f32 * 1.5;
                add_figure(&mut big, &format!("f{i}"), Vec3::new(x, 0.0, z))
            })
            .collect();
        animate(&mut big, &crowd, time);
        let mut scratch = SceneIr::new();
        // Warm, so the measurement is not the first allocation.
        scratch.lower(&big);

        let started = std::time::Instant::now();
        let passes = 100;
        for _ in 0..passes {
            scratch.lower(&big);
        }
        let per_pass = started.elapsed().as_secs_f64() / f64::from(passes) * 1.0e6;
        println!(
            "    {count:>4} figures  {:>5} nodes  {:>5} items  {per_pass:>8.1} us/lower  {:>5.3} us/node",
            big.len(),
            scratch.len(),
            per_pass / big.len() as f64
        );
    }
}

fn main() -> ExitCode {
    let out: PathBuf =
        std::env::args().nth(1).map_or_else(|| PathBuf::from("out/articulated.ppm"), PathBuf::from);

    profile::set_enabled(true);
    profile::begin_frame();

    println!("MUA Engine — articulated");

    let parts = Parts::new();
    let mut scene = Scene::new();
    let figures: Vec<Figure> = (0..5)
        .map(|i| {
            let x = (i as f32 - 2.0) * 1.5;
            add_figure(&mut scene, &format!("figure.{i}"), Vec3::new(x, 0.0, 0.0))
        })
        .collect();
    println!("  scene     {} nodes, {} figures", scene.len(), figures.len());

    let time = 0.42;
    animate(&mut scene, &figures, time);

    let mut ir = SceneIr::new();
    ir.lower(&scene);
    println!("  lowered   {} draw items", ir.len());

    // Muzzle flashes at the gun tips — world positions taken from the scene,
    // which is what an attachment point is for.
    let (_, eye) = camera();
    let basis = CameraBasis::looking_at(eye, Vec3::new(0.0, 0.5, 0.0), Vec3::Y);
    let mut flashes = BillboardBatch::with_capacity(figures.len());
    for figure in &figures {
        if let Some(world) = scene.world_matrix(figure.gun_tip) {
            flashes.add(
                &basis,
                world.transform_point3(Vec3::ZERO),
                Vec2::new(0.42, 0.42),
                time * 7.0,
                Facing::Spherical,
                (0.0, 0.0, 1.0, 1.0),
                [255, 190, 70, 255],
            );
        }
    }
    flashes.sort_back_to_front(eye);
    println!("  billboard {} flashes", flashes.len());

    let mut device = CpuDevice::new();
    let color = match render(&mut device, &ir, &parts, &flashes) {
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
        "  drew      {} draw calls, {} triangles",
        report.counter("articulated.draws").unwrap_or(0),
        device.triangles_submitted()
    );
    print!("{}", report.summary(4));

    report_scaling(time);

    println!();
    println!("  verification");
    if let Some(problem) = verify(&pixels, true) {
        eprintln!("    FAILED: {problem}");
        return ExitCode::FAILURE;
    }
    println!("    ok  every body part is placed by the hierarchy");
    println!("    ok  the muzzle flashes reached the frame");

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

    fn built() -> (Scene, Vec<Figure>) {
        let mut scene = Scene::new();
        let figures = (0..3)
            .map(|i| add_figure(&mut scene, &format!("f{i}"), Vec3::new(i as f32 * 2.0, 0.0, 0.0)))
            .collect();
        (scene, figures)
    }

    fn frame(time: f32) -> Vec<u8> {
        let parts = Parts::new();
        let (mut scene, figures) = built();
        animate(&mut scene, &figures, time);
        let mut ir = SceneIr::new();
        ir.lower(&scene);
        let mut device = CpuDevice::new();
        let color = render(&mut device, &ir, &parts, &BillboardBatch::new()).expect("render");
        device.read_texture(&color).expect("readback")
    }

    #[test]
    fn a_figure_is_a_tree_with_an_attachment_point() {
        let (scene, figures) = built();
        // root, torso, head, 2 shoulders + 2 arms, 2 hips + 2 legs, gun tip:
        // twelve nodes, six of which draw anything.
        assert_eq!(scene.len(), 12 * 3);
        let tip = figures[0].gun_tip;
        assert!(scene.node(tip).expect("alive").meshes.is_empty(), "it draws nothing");
        assert!(scene.is_ancestor(figures[0].root, tip), "and still hangs off the figure");
    }

    #[test]
    fn rotating_a_shoulder_moves_the_hand_not_the_torso() {
        // The property that makes a hierarchy worth having, stated as a test.
        let (mut scene, figures) = built();
        let torso = scene.find("torso").expect("a torso");
        let before_torso = scene.world_matrix(torso).expect("alive").transform_point3(Vec3::ZERO);
        let before_tip =
            scene.world_matrix(figures[0].gun_tip).expect("alive").transform_point3(Vec3::ZERO);

        if let Some(node) = scene.node_mut(figures[0].shoulders[1]) {
            node.local = node.local.with_rotation(Quat::from_axis_angle(Vec3::X, 1.0));
        }

        let after_torso = scene.world_matrix(torso).expect("alive").transform_point3(Vec3::ZERO);
        let after_tip =
            scene.world_matrix(figures[0].gun_tip).expect("alive").transform_point3(Vec3::ZERO);
        assert_eq!(before_torso, after_torso, "the torso must not move");
        assert!((before_tip - after_tip).length() > 0.3, "the gun tip must");
    }

    #[test]
    fn animating_changes_the_image() {
        // A clip that silently did nothing would pass every other check.
        assert_ne!(frame(0.0), frame(0.5));
    }

    #[test]
    fn the_scene_renders_and_verifies() {
        assert_eq!(verify(&frame(0.42), false), None);
    }

    #[test]
    fn lowering_produces_one_item_per_drawn_part() {
        // Eleven nodes per figure, six of which draw: torso, head, two arms,
        // two legs.
        let (mut scene, figures) = built();
        animate(&mut scene, &figures, 0.3);
        let mut ir = SceneIr::new();
        ir.lower(&scene);
        assert_eq!(ir.len(), 6 * figures.len());
    }

    #[test]
    fn hiding_a_figure_removes_exactly_its_parts() {
        let (mut scene, figures) = built();
        let mut ir = SceneIr::new();
        ir.lower(&scene);
        let all = ir.len();

        scene.node_mut(figures[0].root).expect("alive").visible = false;
        ir.lower(&scene);
        assert_eq!(ir.len(), all - 6, "one figure's worth, and no more");
    }

    #[test]
    fn verification_rejects_a_frame_with_no_flashes() {
        // The billboards are the other half of this sample; a frame without
        // them must not pass as one with them.
        let pixels = frame(0.42);
        assert_eq!(verify(&pixels, false), None);
        let problem = verify(&pixels, true).expect("it should fail as flashed");
        assert!(problem.contains("flash"), "{problem}");
    }
}
