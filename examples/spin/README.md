<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# spin

> Author: **Maifee Ul Asad** · License: **MIT**

ECS and job-system throughput, headless. **Renders nothing, deliberately** —
a GPU at this stage would hide which half of the engine is slow.

```bash
make run-spin
make run-spin ARGS="--entities 1000000 --ticks 120 --workers 8"
```

## What it exercises

- `World::spawn_batch` — one archetype, columns reserved up front
- `World::for_each_mut` — a system as a plain function over spans
- `JobPool::parallel_for_mut_indexed` — the same work across workers, with each
  chunk correlating two component columns
- `Time` — fixed timestep, so the measurement is of simulation cost rather than
  wall-clock pacing
- `Arena` — per-frame scratch, reserved once

## Reading the output

`ns per entity per tick` is the number that matters; it is comparable across
entity counts. `% of a 60 Hz frame budget` compares the mean against 16.67 ms.

The verification block at the end confirms the simulation actually modified
every transform — without it, a run that silently did nothing would look like
a very fast one.
