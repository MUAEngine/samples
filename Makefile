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
	@./target/release/terrain --out $(OUT)/terrain.ppm > $(OUT)/terrain.log \
	  && printf '  $(c_ok)ok$(c_off)    terrain  -> $(OUT)/terrain.ppm\n' \
	  || { printf '  $(c_err)FAIL$(c_off)  terrain\n'; cat $(OUT)/terrain.log; exit 1; }
	@printf '  $(c_ok)ok$(c_off)    every sample verified its own output\n'

.PHONY: run-spin
run-spin: release ## Run the ECS throughput sample
	./target/release/spin $(ARGS)

.PHONY: run-triangle
run-triangle: release ## Render a triangle to out/triangle.ppm
	@mkdir -p $(OUT)
	./target/release/triangle $(OUT)/triangle.ppm

.PHONY: run-terrain
run-terrain: release ## Render procedural terrain to out/terrain.ppm
	@mkdir -p $(OUT)
	./target/release/terrain --out $(OUT)/terrain.ppm $(ARGS)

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

.PHONY: clean
clean: ## Remove build outputs
	$(CARGO) clean
	rm -rf $(OUT)
