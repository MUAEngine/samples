<!--
  SPDX-License-Identifier: MIT
  Copyright (c) 2026 Maifee Ul Asad
-->

# MUA Engine — samples

> Author: **Maifee Ul Asad** · License: **MIT**

Sample projects and benchmarks. Every milestone's deliverable lands here.

**Layer L5.** Uses only public API — which is the point. See the
[architecture overview](https://github.com/MUAEngine/docs/blob/main/analysis/04-architecture-overview.md).

---

## Why this repository matters more than it looks

Two project rules depend on it:

1. **Every milestone must end in something a person can run.** A milestone that
   delivers only infrastructure has failed, regardless of how much
   infrastructure it delivered. The runnable thing lands here.
2. **Samples use only public API**, so the engine is forced to be a library
   from the first commit — no "we'll make it embeddable later". That is how
   [goal G4](https://github.com/MUAEngine/docs/blob/main/analysis/01-goals-and-non-goals.md) gets tested rather than
   promised.

The pattern comes from DLA-Future's `miniapp/` and Fission's `sandbox/` — see
the [teardowns](https://github.com/MUAEngine/study/blob/main/teardowns/).

## Planned contents

| Path | Milestone | What |
|------|-----------|------|
| `spin/` | 2027.01 | 100,000 entities rotating, headless, frame-time histogram |
| `triangle/` | 2027.03 | The first pixels |
| `cubes/` | 2027.03 | 50,000 instanced draws |
| `particles/` | 2027.06 | 10 M GPU particles, on both compute backends |
| `game/` | 2027.12 | A small but complete playable sample |
| `benchmarks/` | ongoing | Per-release benchmark results, committed |

## Benchmarks

`benchmarks/<version>/` holds each release's results, committed, so that
**regressions across releases are visible in `git diff` rather than only in
memory**.

Benchmark names are referenced from the
[performance model](https://github.com/MUAEngine/docs/blob/main/analysis/06-performance-model.md), and a performance
claim anywhere in the project must cite one of them. Uncited claims are removed
in review.

| Benchmark | Measures |
|-----------|----------|
| `bench-ecs` | Query iteration, spawn throughput, structural change |
| `bench-jobs` | Scheduling overhead per job and per parallel-for chunk |
| `bench-render` | Draw calls per frame before the CPU bottlenecks |
| `bench-compute` | Particle throughput, CUDA versus portable |
| `bench-assets` | Cold-cache load bandwidth |
| `bench-startup` | Time to first frame, and idle memory |
| `bench-build` | Incremental rebuild time |

## Build

```bash
make              # build all samples that this machine can
make run-spin     # run one
make bench        # all benchmarks, results to target/bench/
make ci
```

## Status

**Scaffold. No code yet.** `spin` is the first deliverable, due with the
[`2027.01` milestone](https://github.com/MUAEngine/docs/blob/main/analysis/08-roadmap.md). It renders nothing
deliberately — adding a GPU at that point would hide which half is slow.

Its exit criterion is that `bench-ecs` and `bench-jobs` produce numbers. They
do not have to be *good* numbers; they have to exist, so that the performance
model stops being a guess.

## Assets

Only assets we can license are committed here. The asset pipeline reads from a
user-provided location rather than bundling content — the
[SanAndreasUnity teardown](https://github.com/MUAEngine/study/blob/main/teardowns/sanandreasunity.md)
is where that principle comes from.

## Documentation

[Roadmap](https://github.com/MUAEngine/docs/blob/main/analysis/08-roadmap.md) ·
[Performance model](https://github.com/MUAEngine/docs/blob/main/analysis/06-performance-model.md) ·
[Architecture](https://github.com/MUAEngine/docs/blob/main/analysis/04-architecture-overview.md)
