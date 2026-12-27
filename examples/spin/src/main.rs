// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Maifee Ul Asad
//
// Author: Maifee Ul Asad

//! `spin` — the first MUA Engine sample.
//!
//! Spawns a large number of entities, rotates them every tick, and reports
//! frame-time statistics. **It renders nothing, deliberately.** Adding a GPU at
//! this stage would hide which half of the engine is slow; this measures the
//! core alone.
//!
//! Run with `make run-spin`, or `cargo run --release -p spin -- --entities 1000000`.

use std::time::{Duration, Instant};

use mua_core::{Component, JobPool, Time, TimeStep, World};
use mua_math::{Affine3, Quat, Vec3};
use mua_mem::Arena;

/// World transform. One cache line — see `Affine3`'s documentation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Transform(Affine3);
impl Component for Transform {}

/// Angular velocity, radians per second about a unit axis.
///
/// Separate from [`Transform`] because it is written once at spawn and read
/// every tick: the hot/cold separation rule from the performance model.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spin {
    axis: Vec3,
    rate: f32,
}
impl Component for Spin {}

struct Config {
    entities: usize,
    ticks: u32,
    workers: usize,
}

fn parse_args() -> Config {
    let mut cfg = Config { entities: 100_000, ticks: 120, workers: 0 };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--entities" | "-n" => {
                i += 1;
                cfg.entities = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(cfg.entities);
            }
            "--ticks" | "-t" => {
                i += 1;
                cfg.ticks = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(cfg.ticks);
            }
            "--workers" | "-w" => {
                i += 1;
                cfg.workers = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "--help" | "-h" => {
                println!(
                    "spin — MUA Engine core throughput sample\n\n\
                     USAGE:\n  spin [--entities N] [--ticks N] [--workers N]\n\n\
                     OPTIONS:\n  \
                     -n, --entities N   entities to simulate (default 100000)\n  \
                     -t, --ticks N      simulation ticks to run (default 120)\n  \
                     -w, --workers N    job pool threads (default: cores - 1)\n"
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("spin: unrecognized argument '{other}'. Try --help.");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    cfg
}

/// Builds the world. Returned separately from the simulation so that spawn cost
/// is measured on its own.
fn build_world(entities: usize) -> (World, Duration) {
    let mut world = World::new();
    let start = Instant::now();
    world.spawn_batch(entities, |i| {
        let f = i as f32;
        (
            Transform(Affine3::from_translation(Vec3::new(
                (f * 0.37).sin() * 50.0,
                (f * 0.11).cos() * 20.0,
                (f * 0.53).sin() * 50.0,
            ))),
            Spin {
                axis: Vec3::new((f * 0.7).sin(), 1.0, (f * 0.3).cos()).normalize(),
                rate: 0.5 + (f * 0.017).sin().abs() * 2.0,
            },
        )
    });
    (world, start.elapsed())
}

/// One simulation tick: rotate every entity.
///
/// A plain function over spans. No `GameObject`, no virtual `update()`.
fn simulate(world: &mut World, dt: f32) {
    world.for_each_mut::<Transform, Spin>(|t, s| {
        let delta = Quat::from_axis_angle(s.axis, s.rate * dt);
        t.0 = Affine3::from_quat(delta).mul_affine(&t.0);
    });
}

/// The same work, split across the job pool.
///
/// Uses `parallel_for_mut_indexed` so each chunk can find its matching entries
/// in the spin column — the common ECS pattern of correlating two columns.
fn simulate_parallel(world: &mut World, pool: &JobPool, dt: f32) -> usize {
    let mut touched = 0;
    for a in world.archetypes_with::<Transform>() {
        // The spin column is read-only here; copy it out because two columns of
        // the same archetype cannot be borrowed through the store at once.
        let Some(spins) = world.archetype_column::<Spin>(a).map(<[Spin]>::to_vec) else {
            continue;
        };
        let Some(transforms) = world.archetype_column_mut::<Transform>(a) else { continue };
        touched += transforms.len();

        let spins = &spins;
        pool.parallel_for_mut_indexed(transforms, 4096, |start, slice| {
            for (i, t) in slice.iter_mut().enumerate() {
                let s = spins[start + i];
                let delta = Quat::from_axis_angle(s.axis, s.rate * dt);
                t.0 = Affine3::from_quat(delta).mul_affine(&t.0);
            }
        });
    }
    touched
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx]
}

fn main() {
    let cfg = parse_args();
    let pool = if cfg.workers == 0 {
        JobPool::with_available_parallelism()
    } else {
        JobPool::new(cfg.workers)
    };

    println!("MUA Engine — spin");
    println!("  entities  {}", cfg.entities);
    println!("  ticks     {}", cfg.ticks);
    println!("  workers   {}", pool.workers());
    println!();

    let (mut world, spawn_time) = build_world(cfg.entities);
    let per_entity_ns = spawn_time.as_nanos() as f64 / cfg.entities as f64;
    println!(
        "  spawned   {} entities in {:.2?} ({:.0} ns/entity, {} archetype)",
        world.len(),
        spawn_time,
        per_entity_ns,
        world.archetype_count()
    );

    // Per-frame scratch, reserved once. The frame loop must not allocate.
    let mut arena = Arena::with_capacity(1 << 20);
    let mut clock = Time::new(60);
    let mut frame_times: Vec<Duration> = Vec::with_capacity(cfg.ticks as usize);

    let run_start = Instant::now();
    let mut ticks_done = 0_u32;

    while ticks_done < cfg.ticks {
        let frame_start = Instant::now();
        arena.reset();

        // Real time is faked at exactly one tick per frame so the measurement
        // is of simulation cost, not of wall-clock pacing.
        clock.advance(clock.tick());
        while let TimeStep::Simulate = clock.step() {
            simulate(&mut world, clock.delta_seconds());
            ticks_done += 1;
        }

        frame_times.push(frame_start.elapsed());
    }

    let total = run_start.elapsed();
    frame_times.sort_unstable();

    let sum: Duration = frame_times.iter().sum();
    let mean = sum / u32::try_from(frame_times.len().max(1)).unwrap_or(1);

    println!();
    println!("  frame time over {} ticks:", frame_times.len());
    println!("    min     {:>10.3?}", frame_times.first().copied().unwrap_or_default());
    println!("    mean    {mean:>10.3?}");
    println!("    p50     {:>10.3?}", percentile(&frame_times, 0.50));
    println!("    p95     {:>10.3?}", percentile(&frame_times, 0.95));
    println!("    p99     {:>10.3?}", percentile(&frame_times, 0.99));
    println!("    max     {:>10.3?}", frame_times.last().copied().unwrap_or_default());

    let per_entity = mean.as_nanos() as f64 / cfg.entities as f64;
    println!();
    println!("    {per_entity:.2} ns per entity per tick");
    let budget_ms = 16.667;
    let mean_ms = mean.as_secs_f64() * 1000.0;
    println!("    {:.1}% of a 60 Hz frame budget", mean_ms / budget_ms * 100.0);

    // Verify the simulation actually did something, so a silently empty run
    // cannot look like a fast one.
    let moved =
        world.collect::<Transform>().iter().filter(|t| !t.0.approx_eq(&Affine3::IDENTITY)).count();
    println!();
    println!("  verification");
    println!("    {moved} of {} transforms were modified", world.len());
    assert!(moved > 0, "the simulation did not modify any transform");

    let stats = pool.stats();
    println!("    job dispatches {} ({} inline)", stats.dispatches, stats.inline_chunks);
    println!("    arena high water {} bytes", arena.stats().high_water);
    println!("    simulated time {:.2?} in {:.2?} wall clock", clock.elapsed(), total);

    // Compare the sequential and parallel paths over identical work, so the
    // speedup figure means something.
    println!();
    println!("  sequential vs parallel, same workload");
    let dt = 1.0 / 60.0;

    let seq_start = Instant::now();
    for _ in 0..10 {
        simulate(&mut world, dt);
    }
    let seq = seq_start.elapsed() / 10;

    let par_start = Instant::now();
    let mut touched = 0;
    for _ in 0..10 {
        touched = simulate_parallel(&mut world, &pool, dt);
    }
    let par = par_start.elapsed() / 10;

    println!("    sequential  {seq:>10.3?}");
    println!("    parallel    {par:>10.3?}  ({} workers, {touched} entities)", pool.workers());
    if par.as_secs_f64() > 0.0 {
        println!("    speedup     {:>10.2}x", seq.as_secs_f64() / par.as_secs_f64());
    }
    assert_eq!(touched, world.len(), "the parallel pass must cover every entity");
}
