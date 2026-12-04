CARGO ?= cargo
NPM ?= npm
ARGS ?=
APP := app
# Bump to the latest release when updating tools (the CI cache key follows this file).
LLVM_COV_VERSION ?= 0.9.2
AUDIT_VERSION ?= 0.23.0
ABOUT_VERSION ?= 0.9.3

.PHONY: build run test fmt fmt-check lint coverage-tools coverage audit-tools audit audit-cargo fetch-ffmpeg app-deps app-browsers app-browser-deps app-frontend app-dev app-audit app-audit-fix package-tools package ffmpeg-sources

# The desktop app embeds its built frontend and needs the FFmpeg sidecars to
# compile (Tauri checks that every bundled program exists), so every target
# that compiles the whole workspace builds the frontend and fetches FFmpeg
# first. Fetching does nothing when the pinned build is already installed.

build: app-frontend fetch-ffmpeg ## Build the workspace
	$(CARGO) build --workspace

run: ## Run frameprint-cli, pass arguments with ARGS="..."
	$(CARGO) run --package frameprint-cli -- $(ARGS)

test: app-frontend app-browsers fetch-ffmpeg ## Run all tests (Rust and the app's frontend)
	$(CARGO) test --workspace
	$(NPM) --prefix $(APP) test

fmt: app-deps ## Format all code with rustfmt and Prettier
	$(CARGO) fmt --all
	$(NPM) --prefix $(APP) run format

fmt-check: app-deps ## Check formatting without changing files
	$(CARGO) fmt --all --check
	$(NPM) --prefix $(APP) run format:check

lint: app-frontend fetch-ffmpeg ## Run clippy, ESLint and the frontend type check, warnings are errors
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(NPM) --prefix $(APP) run lint
	$(NPM) --prefix $(APP) run check

coverage-tools: ## Install cargo-llvm-cov locally (needed once for `make coverage`)
	rustup component add llvm-tools-preview
	$(CARGO) install cargo-llvm-cov --version $(LLVM_COV_VERSION) --locked

coverage: app-frontend fetch-ffmpeg ## Run the tests with coverage and print the percentages
	$(CARGO) llvm-cov --workspace --locked

audit-tools: ## Install cargo-audit locally (needed once for `make audit`)
	$(CARGO) install cargo-audit --version $(AUDIT_VERSION) --locked

audit: audit-cargo app-audit ## Check Cargo.lock and the app's package-lock.json for known vulnerabilities

audit-cargo: ## Check Cargo.lock against the RustSec advisory database
	$(CARGO) audit

fetch-ffmpeg: ## Download the pinned LGPL FFmpeg build into app/src-tauri/binaries/
	$(CARGO) xtask fetch-ffmpeg

# npm ci empties node_modules before installing, so a failed install leaves
# a folder newer than the lock file but incomplete. The stamp is written only
# once it succeeds, and the next npm ci removes it with the rest, so after a
# failure the install runs again.
NODE_STAMP := $(APP)/node_modules/.make-installed

$(NODE_STAMP): $(APP)/package-lock.json
	$(NPM) --prefix $(APP) ci
	touch $@

app-deps: $(NODE_STAMP) ## Install the app's frontend packages (from package-lock.json)

# On Linux, Chromium also needs system libraries, which take sudo to install,
# so `make test` only checks for them and says how to get them.
app-browsers: app-deps ## Install the headless Chromium the frontend's component tests run in (skipped when present)
	$(NPM) --prefix $(APP) run browsers
	@if [ "$$(uname -s)" = Linux ] && ! $(NPM) --prefix $(APP) exec -- playwright install-deps --dry-run chromium > /dev/null 2>&1; then \
		echo "warning: Chromium's system libraries seem to be missing, so the frontend's component tests may fail to start it."; \
		echo "         Run 'make app-browser-deps' once to install them (uses sudo apt-get)."; \
	fi

app-browser-deps: app-deps ## Install the system libraries Chromium needs on Linux (uses sudo; once, before `make test`)
	@if [ "$$(uname -s)" = Linux ]; then \
		$(NPM) --prefix $(APP) exec -- playwright install-deps chromium; \
	else \
		echo "Nothing to install: Chromium needs no extra system libraries here."; \
	fi

app-frontend: app-deps ## Build the app's frontend into app/dist
	$(NPM) --prefix $(APP) run build

app-dev: app-deps fetch-ffmpeg ## Run the desktop app, reloading on changes
	$(NPM) --prefix $(APP) run tauri dev

app-audit: ## Check the app's package-lock.json against the npm advisory database
	$(NPM) --prefix $(APP) audit

app-audit-fix: ## Update vulnerable frontend packages where a fixed version fits package.json
	$(NPM) --prefix $(APP) audit fix

package-tools: ## Install cargo-about locally (needed once for `make package`)
	$(CARGO) install cargo-about --version $(ABOUT_VERSION) --features cli --locked

package: ## Build this system's release files (installer, AppImage/.deb, CLI archive) into release/<version>/
	$(CARGO) xtask package

ffmpeg-sources: ## Download the FFmpeg source mirror's files into release/ffmpeg-<version>/
	$(CARGO) xtask ffmpeg-sources
