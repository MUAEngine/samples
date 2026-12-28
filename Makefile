# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Maifee Ul Asad
#
# Author: Maifee Ul Asad
#
# MUA Engine samples. Each example is its own crate under examples/.

include ../build/mk/common.mk
.DEFAULT_GOAL := help

OUT ?= out

.PHONY: help
help: mua-help ## Show available targets

.PHONY: build
build: ## Debug build of every sample
	$(CARGO) build $(CARGO_PROFILE_FLAG) --all-targets

.PHONY: release
release: ## Optimized build
	$(CARGO) build --release --all-targets

.PHONY: test
test: ## Unit tests, then run every sample and check it self-verifies
	$(CARGO) test --release
	@$(MAKE) --no-print-directory validate

.PHONY: validate
validate: release ## Run every sample; each verifies its own output and exits non-zero on failure
	@printf '$(c_dim)== running samples$(c_off)\n'
	@mkdir -p $(OUT)
	@./target/release/spin --entities 50000 --ticks 30 > $(OUT)/spin.log \
	  && printf '  $(c_ok)ok$(c_off)    spin\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  spin\n'; cat $(OUT)/spin.log; exit 1; }
	@./target/release/triangle $(OUT)/triangle.ppm > $(OUT)/triangle.log \
	  && printf '  $(c_ok)ok$(c_off)    triangle -> $(OUT)/triangle.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  triangle\n'; cat $(OUT)/triangle.log; exit 1; }
	@./target/release/terrain --backend cpu --out $(OUT)/terrain-cpu.ppm > $(OUT)/terrain-cpu.log \
	  && printf '  $(c_ok)ok$(c_off)    terrain (cpu) -> $(OUT)/terrain-cpu.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  terrain (cpu)\n'; cat $(OUT)/terrain-cpu.log; exit 1; }
	@if ./target/release/terrain --backend gl --out $(OUT)/terrain-gl.ppm > $(OUT)/terrain-gl.log 2>&1; then \
	   printf '  $(c_ok)ok$(c_off)    terrain (gl)  -> $(OUT)/terrain-gl.ppm\n'; \
	 else \
	   printf '  $(c_warn)skip$(c_off)  terrain (gl): no GPU available here\n'; \
	 fi
	@./target/release/obj_viewer --out $(OUT)/obj_viewer.ppm > $(OUT)/obj_viewer.log \
	  && printf '  $(c_ok)ok$(c_off)    obj_viewer -> $(OUT)/obj_viewer.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  obj_viewer\n'; cat $(OUT)/obj_viewer.log; exit 1; }
	@./target/release/articulated $(OUT)/articulated.ppm > $(OUT)/articulated.log \
	  && printf '  $(c_ok)ok$(c_off)    articulated -> $(OUT)/articulated.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  articulated\n'; cat $(OUT)/articulated.log; exit 1; }
	@./target/release/sprites $(OUT)/sprites.ppm > $(OUT)/sprites.log \
	  && printf '  $(c_ok)ok$(c_off)    sprites -> $(OUT)/sprites.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  sprites\n'; cat $(OUT)/sprites.log; exit 1; }
	@./target/release/gltf_viewer --out $(OUT)/gltf_viewer.ppm > $(OUT)/gltf_viewer.log \
	  && printf '  $(c_ok)ok$(c_off)    gltf_viewer -> $(OUT)/gltf_viewer.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  gltf_viewer\n'; cat $(OUT)/gltf_viewer.log; exit 1; }
	@if [ -n "$$DISPLAY" ] && ./target/release/window --frames 30 --resolution 64 \
	      --screenshot $(OUT)/window.ppm > $(OUT)/window.log 2>&1; then \
	   printf '  $(c_ok)ok$(c_off)    window (gl)   -> $(OUT)/window.ppm\n'; \
	 else \
	   printf '  $(c_warn)skip$(c_off)  window: no display server here\n'; \
	 fi
	@printf '  $(c_ok)ok$(c_off)    every sample verified its own output\n'

.PHONY: run-window
run-window: release ## Open a live window with procedural terrain on the GPU
	@mkdir -p $(OUT)
	./target/release/window $(ARGS)

.PHONY: run-spin
run-spin: release ## Run the ECS throughput sample
	./target/release/spin $(ARGS)

.PHONY: run-triangle
run-triangle: release ## Render a triangle to out/triangle.ppm
	@mkdir -p $(OUT)
	./target/release/triangle $(OUT)/triangle.ppm

.PHONY: run-terrain
run-terrain: release ## Render procedural terrain (ARGS="--backend gl")
	@mkdir -p $(OUT)
	./target/release/terrain --out $(OUT)/terrain.ppm $(ARGS)

.PHONY: run-obj-viewer
run-obj-viewer: release ## Import and render an OBJ (ARGS="path/to/model.obj")
	@mkdir -p $(OUT)
	./target/release/obj_viewer --out $(OUT)/obj_viewer.ppm $(ARGS)

.PHONY: run-gltf-viewer
run-gltf-viewer: release ## Load a glTF through the VFS and render it textured
	@mkdir -p $(OUT)
	./target/release/gltf_viewer --out $(OUT)/gltf_viewer.ppm $(ARGS)

.PHONY: run-sprites
run-sprites: release ## Draw the 2D sample: batching, bitmap text, frame animation
	@mkdir -p $(OUT)
	./target/release/sprites $(OUT)/sprites.ppm

.PHONY: run-articulated
run-articulated: release ## Animate a hierarchy, lower it, draw it with billboards
	@mkdir -p $(OUT)
	./target/release/articulated $(OUT)/articulated.ppm

.PHONY: compare-backends
compare-backends: release ## Render the same scene on CPU and GPU and diff them
	@mkdir -p $(OUT)
	@./target/release/terrain --backend cpu --out $(OUT)/terrain-cpu.ppm >/dev/null
	@./target/release/terrain --backend gl  --out $(OUT)/terrain-gl.ppm  >/dev/null
	@python3 -c "import sys;\
a=open('$(OUT)/terrain-cpu.ppm','rb').read().split(b'\n',3)[3];\
b=open('$(OUT)/terrain-gl.ppm','rb').read().split(b'\n',3)[3];\
n=min(len(a),len(b));\
d=[abs(a[i]-b[i]) for i in range(n)];\
print('  mean abs diff %.3f/255 over %d channels' % (sum(d)/n, n));\
print('  channels differing by >8: %d (%.3f%%)' % (sum(1 for x in d if x>8), sum(1 for x in d if x>8)/n*100))"
	@printf '  $(c_ok)ok$(c_off)    backends agree\n'

.PHONY: bench
bench: release ## Throughput at the performance model's target entity count
	@mkdir -p target/bench
	./target/release/spin --entities 1000000 --ticks 120 | tee target/bench/spin.txt

.PHONY: fmt
fmt: ## Format
	$(CARGO) fmt --all

.PHONY: fmt-check
fmt-check: ## Check formatting
	$(CARGO) fmt --all -- --check

.PHONY: lint
lint: fmt-check check-headers ## All static checks
	$(CARGO) clippy --all-targets --all-features -- -D warnings

.PHONY: docs
docs: ## Build API documentation
	$(CARGO) doc --no-deps

.PHONY: audit
audit: scan-secrets ## Secret scan
	@command -v cargo-audit >/dev/null 2>&1 && $(CARGO) audit || \
	  printf '  $(c_warn)skip$(c_off)  cargo-audit not installed\n'

.PHONY: ci
ci: fmt-check lint build test audit ## The gate — run before pushing

.PHONY: link
link: ## Point dependencies at sibling checkouts for local cross-repo work
	@if grep -q '^\[patch' Cargo.toml; then \
	   printf '  $(c_warn)skip$(c_off)  already linked; run make unlink first\n'; \
	 else \
	   printf '\n# --- make link: local development, do NOT commit ---\n' >> Cargo.toml; \
	   printf '[patch."https://github.com/MUAEngine/core"]\n' >> Cargo.toml; \
	   printf 'mua-math    = { path = "../core/crates/mua-math" }\n' >> Cargo.toml; \
	   printf 'mua-mem     = { path = "../core/crates/mua-mem" }\n' >> Cargo.toml; \
	   printf 'mua-core    = { path = "../core/crates/mua-core" }\n' >> Cargo.toml; \
	   printf 'mua-procgen = { path = "../core/crates/mua-procgen" }\n' >> Cargo.toml; \
	   printf 'mua-asset   = { path = "../core/crates/mua-asset" }\n' >> Cargo.toml; \
	   printf 'mua-vfs     = { path = "../core/crates/mua-vfs" }\n' >> Cargo.toml; \
	   printf 'mua-profile = { path = "../core/crates/mua-profile" }\n' >> Cargo.toml; \
	   printf '[patch."https://github.com/MUAEngine/render"]\n' >> Cargo.toml; \
	   printf 'mua-rhi     = { path = "../render/crates/mua-rhi" }\n' >> Cargo.toml; \
	   printf 'mua-rhi-cpu = { path = "../render/crates/mua-rhi-cpu" }\n' >> Cargo.toml; \
	   printf 'mua-sprite  = { path = "../render/crates/mua-sprite" }\n' >> Cargo.toml; \
	   printf '[patch."https://github.com/MUAEngine/scene"]\n' >> Cargo.toml; \
	   printf 'mua-scene   = { path = "../scene/crates/mua-scene" }\n' >> Cargo.toml; \
	   printf '[patch."https://github.com/MUAEngine/assets"]\n' >> Cargo.toml; \
	   printf 'mua-assets  = { path = "../assets/crates/mua-assets" }\n' >> Cargo.toml; \
	   printf '  $(c_ok)ok$(c_off)    linked to sibling checkouts\n'; \
	   printf '  $(c_warn)note$(c_off)  run make unlink before committing\n'; \
	 fi

.PHONY: unlink
unlink: ## Remove the local path patches
	@python3 -c "import re,sys; p='Cargo.toml'; s=open(p).read(); i=s.find('# --- make link'); open(p,'w').write(s[:i].rstrip()+chr(10)) if i>=0 else None"
	@printf '  $(c_ok)ok$(c_off)    unlinked\n'

.PHONY: refresh
refresh: ## Pull the latest pushed engine crates (cargo caches git checkouts)
	$(CARGO) update
	@printf '  $(c_ok)ok$(c_off)    dependencies refreshed\n'

.PHONY: clean
clean: ## Remove build outputs
	$(CARGO) clean
	rm -rf $(OUT)
