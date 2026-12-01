CARGO ?= cargo
ARGS ?=
# Bump to the latest release when updating tools (the CI cache key follows this file).
LLVM_COV_VERSION ?= 0.9.2
AUDIT_VERSION ?= 0.23.0

.PHONY: build run test fmt fmt-check lint coverage-tools coverage audit-tools audit fetch-ffmpeg

build: ## Build the workspace
	$(CARGO) build --workspace

run: ## Run frameprint-cli, pass arguments with ARGS="..."
	$(CARGO) run --package frameprint-cli -- $(ARGS)

test: ## Run all tests
	$(CARGO) test --workspace

fmt: ## Format all code with rustfmt
	$(CARGO) fmt --all

fmt-check: ## Check formatting without changing files
	$(CARGO) fmt --all --check

lint: ## Run clippy, warnings are errors
	$(CARGO) clippy --workspace --all-targets -- -D warnings

coverage-tools: ## Install cargo-llvm-cov locally (needed once for `make coverage`)
	rustup component add llvm-tools-preview
	$(CARGO) install cargo-llvm-cov --version $(LLVM_COV_VERSION) --locked

coverage: ## Run the tests with coverage and print the percentages
	$(CARGO) llvm-cov --workspace --locked

audit-tools: ## Install cargo-audit locally (needed once for `make audit`)
	$(CARGO) install cargo-audit --version $(AUDIT_VERSION) --locked

audit: ## Check Cargo.lock against the RustSec advisory database
	$(CARGO) audit

fetch-ffmpeg: ## Download the pinned LGPL FFmpeg build into app/src-tauri/binaries/
	$(CARGO) xtask fetch-ffmpeg
