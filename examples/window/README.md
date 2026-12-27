<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# window

> Author: **Maifee Ul Asad** · License: **MIT**

The engine on a real screen: a window, procedural terrain, GPU rendering, and a
camera you can move.

```bash
make run-window
make run-window ARGS="--seed 42 --resolution 256"
```

| Input | Does |
|-------|------|
| arrows / WASD | orbit |
| Q / E | height |
| wheel | zoom |
| R | reseed the world |
| Escape | quit |

## This sample owns the loop

The engine never calls back into this file. It polls the window, steps a
fixed-timestep clock, and submits draws — all from code a user wrote. That is
[goal G4](https://github.com/MUAEngine/docs/blob/main/analysis/01-goals-and-non-goals.md)
being tested rather than promised.

## Verifying what is on screen

`--frames N --screenshot PATH` runs N frames, reads the **GL default
framebuffer**, and writes it out. Two things made that necessary:

1. An X11 screenshot of a direct-rendered GL window captures black — the X
   server never holds those pixels. The driver has to be asked instead.
2. The capture happens **before** `eglSwapBuffers`. After a swap the back
   buffer's contents are undefined, and reading then returns black — which
   looks exactly like a renderer drawing nothing.

The check requires real colour variety rather than "not the clear colour". An
earlier version used the latter and passed on an all-black frame, because black
is also not sky.

## Measured

1024×640, 32,768 triangles per frame, NVIDIA RTX 3060:

| | |
|---|---|
| mean frame | 16.36 ms (vsync-locked to 60 Hz) |
| p99 | 19.78 ms |

The timing is bounded by the display, not the GPU — `present()` blocks until
the next refresh.
