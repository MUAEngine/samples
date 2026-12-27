<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# terrain

> Author: **Maifee Ul Asad** · License: **MIT**

Procedural generation end to end: fractal noise to heightmap to mesh to
elevation colouring to rendered image. **No asset files are read.**

```bash
make run-terrain
make run-terrain ARGS="--seed 42 --resolution 128"
```

## Programming-first, demonstrated

The entire scene is a pure function of one 64-bit seed. A world is stored as
eight bytes, not as geometry. The sample regenerates the mesh from the same
seed and asserts the two are byte-identical, so the determinism claim is
checked rather than stated.

## Pipeline

| Stage | Crate | What |
|-------|-------|------|
| Noise | `mua-procgen` | 6-octave fractal Brownian motion |
| Mesh | `mua-procgen` | grid displaced by the heightmap, area-weighted normals |
| Colour | this sample | elevation bands: water, sand, grass, rock, snow |
| Render | `mua-rhi-cpu` | depth-tested rasterization, directional light |
| Verify | this sample | mesh well-formed, frame shaded, elevation has range |

## Verification

- the generated mesh passes `Mesh::validate`
- 15–95% of the frame is covered
- at least 20 distinct luminances are present — a flat result means normals or
  lighting are not reaching the rasterizer
- the heightmap has real elevation range rather than being nearly flat

## Camera framing

The camera is placed from the terrain's own extent rather than at a fixed
distance, so framing holds at any `--resolution`. A hardcoded distance looked
right at one resolution and put the camera inside the mesh at another.
