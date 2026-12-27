<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# triangle

> Author: **Maifee Ul Asad** · License: **MIT**

The smallest thing that proves the render path works: a gradient triangle,
rendered offscreen and written to `out/triangle.ppm`.

```bash
make run-triangle
```

## The point is the verification

A sample that draws nothing still exits zero, so this one checks:

- something was drawn at all
- coverage is 10–45% of the frame
- the centre is covered and the top-left corner is not
- each vertex colour dominates nearest its own vertex

The last check finds where each channel actually peaks rather than sampling
hardcoded pixel coordinates. The first version did the latter and broke
immediately when the camera moved — the lesson being that a test tied to a
projection is testing the projection.

## Backend generic

`render` is generic over `D: Device`, so the same function runs on any backend
and is monomorphized per backend with no dispatch
([ADR-0009](https://github.com/MUAEngine/docs/blob/main/adr/0009-compile-time-polymorphism.md)).
