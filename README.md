<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# MUA Engine — samples

> Author: **Maifee Ul Asad** · License: **MIT**

Runnable samples and benchmarks. Each lives in its own crate under
[`examples/`](examples/) so it can be read, built and run on its own.

**Layer L5.** Uses only public API — which is the point. See the
[architecture overview](https://github.com/MUAEngine/docs/blob/main/analysis/04-architecture-overview.md).

---

## Quick start

```bash
make run-terrain     # procedural terrain -> out/terrain.ppm
make run-triangle    # a triangle        -> out/triangle.ppm
make run-spin        # ECS throughput, headless
make validate        # run all three; each verifies its own output
```

---

## Samples

| Sample | What it demonstrates | Output |
|--------|----------------------|--------|
| [`spin`](examples/spin/) | ECS and job-system throughput, headless | frame-time statistics |
| [`triangle`](examples/triangle/) | The smallest complete render path | `out/triangle.ppm` |
| [`terrain`](examples/terrain/) | Procedural generation end to end | `out/terrain.ppm` |
| [`window`](examples/window/) | A live GL window, input and present | an on-screen window |
| [`obj_viewer`](examples/obj_viewer/) | Importing and rendering a mesh from disk | `out/obj_viewer.ppm` |
| [`gltf_viewer`](examples/gltf_viewer/) | The whole asset path: VFS, asset store, glTF, PNG, textured draw | `out/gltf_viewer.ppm` |
| [`sprites`](examples/sprites/) | 2D batching, bitmap text, frame animation, nearest filtering | `out/sprites.ppm` |
| [`articulated`](examples/articulated/) | A transform hierarchy, animated, lowered, drawn, with billboards | `out/articulated.ppm` |

### `articulated` — the hierarchy, and what it is for

```bash
make run-articulated
```

Five rigid segmented figures — a torso with a head, two arms, two legs — walking
by **rotating their joints**, which is how a 1990s arcade shooter's enemies
worked and what this engine could not do until the importer stopped flattening.
Plus a muzzle flash billboard at an attachment point that draws nothing itself.

The test that states the point: *rotating a shoulder moves the hand and not the
torso*. A baked hierarchy fails it by construction.

It also measures what it can honestly measure:

```text
   5 figures     60 nodes     30 items     1.9 us/lower   0.032 us/node
  50 figures    600 nodes    300 items    14.2 us/lower   0.024 us/node
 500 figures   6000 nodes   3000 items   148.6 us/lower   0.025 us/node
```

**Lowering is linear and effectively free** — a 500-figure crowd costs 0.9% of a
16 ms frame. That answers an open question from the
[Mitsuba teardown](https://github.com/MUAEngine/study/blob/main/teardowns/mitsuba3.md):
an offline renderer lowers once per scene and we lower sixty times a second, so
whether we would need incremental or cached lowering was genuinely unknown.
Measured, we do not — and the dirty-tracking scheme that would have bought it is
a source of bugs we now do not have to carry.

The rendering side's answer is not this sample's to give: a software rasterizer
costs per pixel and a GPU costs per draw call, so the instancing question needs
a GL measurement at a scale we have no content for yet.

### `gltf_viewer` — every layer, together

```bash
make run-gltf-viewer                                # the bundled sphere
make run-gltf-viewer ARGS="models/sphere.gltf"      # external buffer and texture
make run-gltf-viewer ARGS="models/torus.obj"        # the same path, another format
```

A file on disk becomes a textured frame, through every piece in turn: the VFS
mounts a content directory, the asset store loads and reference-counts and
records dependencies, `mua-assets` parses the glTF and decodes the PNG, and the
RHI uploads the texture and draws.

Every other sample tests one layer. This one exists because the layers were each
correct on their own and had never been asked to work together — and it found
two things immediately:

1. **`gltf::load` could only read buffers from the filesystem.** A `.glb`
   loaded through the VFS; a `.gltf` with an external `.bin` beside it did not.
   Neither crate was wrong on its own; the seam between them had no door in it.
   `gltf::parse_with` is that door.
2. **Its own texture check was broken.** `p[0] > p[2] + 24` on `u8` wrapped at
   256, so a grey pixel counted as warm and an untextured render passed the
   texture test. The test meant to catch a missing texture was the thing that
   was missing.

The verification asserts the texture *reached the frame*: both checkerboard
hues present, in quantity. Coverage and shading would pass an untextured render
of the same model, which is precisely the failure worth catching here — every
layer working and the texture quietly not arriving. There is a test that
renders exactly that and requires it to fail.

### `obj_viewer` — the other half of programming-first

"Programming-first" is not "programming-only". A terrain generator still needs
a rock to scatter, and nobody writes a rock as a vertex list. This sample reads
a Wavefront OBJ and renders it:

```bash
make run-obj-viewer                            # the bundled torus
make run-obj-viewer ARGS="path/to/model.obj"   # your own
```

The bundled model is deliberately awkward in the ways real exported files are:
quads rather than triangles, texture coordinates with their own index space
including the wrap seam, and **no vertex normals at all**, so the importer
generates them. Verification checks that shading *varies*, not merely that
pixels were drawn — coverage alone would pass a mesh whose normals are all
identical.

### `terrain` — programming-first, demonstrated

Generates a heightmap from fractal noise, builds a mesh, colours it by
elevation, renders it, and verifies the result. **No asset files are read.**
The entire scene is a pure function of one 64-bit seed:

```bash
make run-terrain ARGS="--seed 42 --resolution 128"
```

The sample regenerates the mesh from the same seed and asserts the two are
identical, so the determinism claim is checked rather than stated.

It also runs on **either backend**:

```bash
make run-terrain ARGS="--backend gl"    # NVIDIA RTX 3060, GL 4.3
make run-terrain ARGS="--backend cpu"   # software rasterizer
make compare-backends                    # render both and diff them
```

`--backend auto` ranks GL first and falls back to the software rasterizer with
the reason logged — never silently.

| | device setup | draw + readback |
|---|---|---|
| GL (RTX 3060) | 125.6 ms (one-time EGL init) | **2.53 ms** |
| CPU rasterizer | 150 ns | 6.53 ms |

The two images agree to a **mean absolute difference of 0.19/255**; 3 of
768,000 channels differ by more than 8. Setup is reported separately because
folding a one-time 125 ms EGL init into frame time would make the GPU look
slower than software, which would be a lie.

### `triangle` — the render path, verified

Renders a gradient triangle and then **checks the pixels**: that something was
drawn at all, that coverage is 10–45% of the frame, that the centre is covered
and the corners are not, and that each vertex colour dominates nearest its own
vertex. It finds where each channel actually peaks rather than sampling
hardcoded coordinates — the first version did the latter and broke the moment
the camera moved.

### `spin` — the core, measured

One million entities, rotated every tick, with no GPU involved. Rendering
nothing is deliberate: a GPU at this stage would hide which half is slow.

---

## Every sample verifies itself

A sample that draws nothing still exits zero. So each one checks its own output
and returns a non-zero exit code when the check fails, which is what makes
`make validate` meaningful. With no hosted CI
([ADR-0005](https://github.com/MUAEngine/docs/blob/main/adr/0005-no-github-actions-local-ci.md)) this is a real part of
the project's test coverage, not a demo.

```
== running samples
  ok    spin
  ok    triangle -> out/triangle.ppm
  ok    terrain  -> out/terrain.ppm
  ok    every sample verified its own output
```

## Output format

Samples write binary PPM (P6). No image dependency is needed to produce it, and
every viewer reads it. To convert:

```bash
convert out/terrain.ppm out/terrain.png     # ImageMagick
ffmpeg -i out/terrain.ppm out/terrain.png   # or ffmpeg
```

## Measured results

From `make bench` on a 16-core x86-64 machine, debug-free release build.
These are the first real numbers the project has; the
[performance model](https://github.com/MUAEngine/docs/blob/main/analysis/06-performance-model.md) is being corrected
against them rather than the other way round.

| Metric | Measured |
|--------|----------|
| Entity spawn | ~109 ns/entity, batched |
| Transform+rotate, 1 M entities, single thread | 19.7 ms/tick |
| Transform+rotate, 1 M entities, 15 workers | 5.4 ms/tick (3.59× speedup) |
| Terrain generation, 9409 vertices | 1.04 ms |
| Software rasterization, 18 432 triangles at 640×400 | 6.4 ms |

**The single-threaded path misses the 4 ms simulation budget by a factor of
five.** That is the most useful thing these numbers say, and it is why
`bench-jobs` exists before the scheduler does.

## Why samples use only public API

The engine is forced to be a library from the first commit, because something
outside it must link it — no "we'll make it embeddable later", which is a
promise projects rarely keep. If a sample needs something the public API cannot
express, the API is wrong. That is [goal G4](https://github.com/MUAEngine/docs/blob/main/analysis/01-goals-and-non-goals.md)
being tested rather than promised.

## Assets

Only assets we can license are committed here, and currently there are none —
`terrain` generates its content instead. The asset pipeline reads from a
user-provided location rather than bundling content.

## Documentation

[Roadmap](https://github.com/MUAEngine/docs/blob/main/analysis/08-roadmap.md) ·
[Performance model](https://github.com/MUAEngine/docs/blob/main/analysis/06-performance-model.md) ·
[Architecture](https://github.com/MUAEngine/docs/blob/main/analysis/04-architecture-overview.md) ·
[Contributing](https://github.com/MUAEngine/docs/blob/main/CONTRIBUTING.md)
