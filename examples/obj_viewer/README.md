<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# obj_viewer

> Author: **Maifee Ul Asad** · License: **MIT**

Imports a Wavefront OBJ and renders it.

```bash
make run-obj-viewer                              # the bundled torus
make run-obj-viewer ARGS="path/to/model.obj"     # your own
```

Every other sample generates its geometry. This one reads a file somebody else
wrote, which is a different problem: the data arrives in a layout the GPU
cannot use, in a unit nobody recorded, possibly missing the attributes the
shading needs.

## What it demonstrates

**Import, convert, draw.** `obj::load` → `Vec<Vertex>` → `draw_indexed`. The
conversion is nearly a memcpy, because
[`mua_assets::Mesh`](https://github.com/MUAEngine/assets) was defined to match
the RHI's vertex layout. The one piece of real work is the material colour,
which OBJ keeps per mesh and the renderer wants per vertex.

**Scale normalization.** Models arrive in whatever unit the artist's scene
used — metres, centimetres, inches — and **OBJ records none of it**. Without
`Mesh::normalize_scale`, a loaded model is either invisible or fills the
screen, which looks exactly like a broken importer. The sample prints the
source bounds so you can see what it corrected.

**Verification, not trust.** An importer that silently produces garbage still
exits zero. The sample checks coverage, that the frame edges are clear, and —
the part that matters — that **shading varies smoothly**. Coverage alone would
pass a mesh whose normals are all identical or all zero; a torus lit by one
directional light must show a continuous range of brightnesses.

## The bundled model

`assets/models/torus.obj` is deliberately awkward, in the ways real exported
files are:

- **Quads, not triangles** — 1,152 of them, fan-triangulated at import.
- **Texture coordinates with their own index space**, including the wrap seam,
  which splits 73 of the 1,152 ring vertices into two. One position, two UVs:
  that is what a seam *is*.
- **No vertex normals at all.** The importer generates them, area-weighted and
  accumulated across the seam. A smooth curved surface is exactly where a wrong
  normal is immediately visible — get the seam handling wrong and a crease runs
  the whole way round the torus.
- A **material library** next to it, found by `mtllib`.

Back-face culling is on, which is the test that winding survived import: with
culling off a reversed face is merely invisible, with it on a reversed face
punches a hole.

## Output

```text
  imported  1 meshes, 1225 vertices, 2304 triangles, 1 materials
  bounds    (-0.80, -0.22, -0.80) .. (0.80, 0.22, 0.80)  [fit to 1.6]
  submitted 2304 triangles, 1216 rasterized

  verification
    ok  59330 pixels drawn (22.0% coverage)
    ok  the frame edges are clear; the model is framed
    ok  shading varies smoothly, so the generated normals are usable
```

1,225 vertices from 1,152 positions is the seam, visible in the numbers.
Roughly half the triangles surviving is the far side of a closed surface
facing away.
