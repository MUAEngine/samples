<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# gltf_viewer

> Author: **Maifee Ul Asad** · License: **MIT**

A file on disk becomes a textured frame, through every layer in turn.

```bash
make run-gltf-viewer                              # the bundled sphere (.glb)
make run-gltf-viewer ARGS="models/sphere.gltf"    # external buffer and texture
make run-gltf-viewer ARGS="models/torus.obj"      # the same path, another format
```

```text
mua-vfs      mount a content directory
  → mua-asset    load, reference-count, record dependencies
  → mua-assets   parse the glTF, decode the PNG
  → mua-rhi      upload the texture, draw, read back
  → verify       check the pixels, not the exit code
```

## Why this sample exists

Every other sample tests one layer. The layers here were each correct on their
own and had never been asked to work together, which is where the interesting
failures live. It found two before it worked once:

**1. `gltf::load` could only read buffers from the filesystem.** A `.glb`
loaded through the VFS; a `.gltf` with an external `.bin` beside it did not,
because the parser had no way to ask anyone but `std::fs`. Neither crate was
wrong on its own — the seam between them had no door in it.
[`gltf::parse_with`](https://github.com/MUAEngine/assets) is that door, and it
takes the closure this sample supplies.

**2. The sample's own texture check was broken.** It compared
`p[0] > p[2] + 24` on `u8`, and `232 + 24` wraps to `0` in release — so a grey
pixel counted as warm, and an untextured render passed the texture test. The
check meant to catch a missing texture was itself the thing missing. It
compares in `i32` now, and the comment says why.

## What the verification asserts

Coverage and shading would pass an untextured render of the same model. That is
precisely the failure worth catching: every layer working and the texture
quietly not arriving. So the check requires **both checkerboard hues to be
present, in quantity** — and there is a test that renders the model with no
texture and requires that check to fail.

## The content directory

`MODEL` is a path **inside the content directory**, not on the real filesystem,
because the engine reads through a mount. `assets/models/` holds:

| File | What it exercises |
|------|-------------------|
| `sphere.glb` | Buffers and the PNG embedded in one binary container |
| `sphere.gltf` + `sphere.bin` + `checker.png` | External buffer and texture, resolved through the VFS |
| `torus.obj` + `torus.mtl` | A different format through the same loader |

The sphere's UVs span 3×2 tiles, so wrapping is visible, and its texture has a
dark border that makes the tile edges obvious.

A path that tries to leave the mount — `../Cargo.toml`, `/etc/passwd`,
`models/../../Cargo.toml` — is refused by the VFS before the asset system sees
it. There is a test for each.

## Hot reload

`Assets::reload_changed` is exercised by a test rather than a flag: it mounts an
overlay, replaces `checker.png` in it, and asserts that **the model** reloaded
and named the texture as the cause. The model is what holds the texture, so
reloading only the image would leave it holding the old one.

## Output

```text
  imported  1 meshes, 861 vertices, 1600 triangles, 1 materials, 1 images
  texture   64x64, 16384 bytes decoded
  backend   cpu (sampling: true)
  submitted 1600 triangles, 1073 rasterized, textured

  verification
    ok  the model is drawn and framed
    ok  shading varies, so the normals survived import
    ok  both texture colours are present, so sampling reached the frame
```

GL and Vulkan do not sample textures yet and say so, so the sample would draw
the model untextured on them and report it — rather than showing a black sphere.
