# Seshat Studio (apps/seshat-studio): the React page in an Electron window, the Rust host beside it as `seshat-rs serve`.
#
# The page is a Vite project. Ways to work:
#   make dev-web      the host as `seshat-rs serve` + the page in a browser: quick, no window, DevTools of the browser.
#   make studio-dev   the real window (Electron), the host beside it, the page served by Vite with hot reload.

.PHONY: studio-install studio-typecheck studio-test studio-build studio-dev studio-pack studio-bundle dev-web sandboxd pdfium

# The sandbox sidecar (sidecars/seshat-sandboxd, ADR 0010): built apart (outside the workspace); the host starts it, and SESHAT_SANDBOXD
# points a development window at it.
SANDBOXD_DIR    := sidecars/seshat-sandboxd
SANDBOXD_BIN    := $(abspath $(or $(CARGO_TARGET_DIR),$(SANDBOXD_DIR)/target))/release/seshat-sandboxd$(EXE)
# The host program the Electron window starts (its debug build, in CARGO_TARGET_DIR when it is set), and its release build for the installer.
HOST_BIN        := $(abspath $(or $(CARGO_TARGET_DIR),$(ROOT)/target))/debug/seshat-rs$(EXE)
HOST_RELEASE    := $(abspath $(or $(CARGO_TARGET_DIR),$(ROOT)/target))/release/seshat-rs$(EXE)
PDFIUM_DIR      := $(CACHE_DIR)/pdfium

STUDIO_PORT     ?= 5188
WEB_HOST_PORT   ?= 8090
WEB_TOKEN       ?= dev-token
STUDIO_FRESH    ?=
# The throwaway data folders live under .cache/ only.
STUDIO_DATA     := $(CACHE_DIR)/studio-data
WEB_DATA        := $(CACHE_DIR)/web-data

studio-install: ## Install Seshat Studio's Node dependencies (npm ci when the lock file is there); Electron's program is fetched by npm
	@cd $(STUDIO_DIR) && if [ -f package-lock.json ]; then $(NPM) ci --no-audit --no-fund; else $(NPM) install --no-audit --no-fund; fi

studio-typecheck: ## Type-check the page (tsc, no output)
	@test -d $(STUDIO_DIR)/node_modules || { echo "no node_modules: make studio-install"; exit 1; }
	cd $(STUDIO_DIR) && $(NPM) run --silent typecheck

studio-test: ## Run the page's unit tests (vitest: the pure functions of the chat)
	@test -d $(STUDIO_DIR)/node_modules || { echo "no node_modules: make studio-install"; exit 1; }
	cd $(STUDIO_DIR) && $(NPM) run --silent test

studio-build: ## Build the page into apps/seshat-studio/dist
	cd $(STUDIO_DIR) && $(NPM) run --silent build

# The window starts Vite on $(STUDIO_PORT) and Electron on it (scripts/dev.mjs); Electron starts the host program (HOST_BIN, built here
# first) on a free port, with its own data folder under the app's data (userData).
# STUDIO_FRESH=1 uses a throwaway data folder (.cache/studio-data, emptied first): a brand new install, nothing of your real
# data is read or written.
studio-dev: sandboxd ## Run the Studio window with hot reload (STUDIO_FRESH=1: start as a brand new install)
	@test -d $(STUDIO_DIR)/node_modules || { echo "no node_modules: make studio-install"; exit 1; }
	$(CARGO) build -p seshat-cli
	@$(if $(STUDIO_FRESH),$(MAKE) --no-print-directory clean-studio-data &&) true
	cd $(STUDIO_DIR) && SESHAT_HOST_BIN="$(HOST_BIN)" SESHAT_SANDBOXD="$(SANDBOXD_BIN)" $(if $(STUDIO_FRESH),SESHAT_STUDIO_DATA="$(STUDIO_DATA)") $(NPM) run --silent dev

# The installer (electron-builder): the page built, the host program in release, the sandbox sidecar and pdfium staged in apps/seshat-studio/host
# (resources/host in the app, where the host finds its sidecar and pdfium), then NSIS on Windows; deb, rpm and AppImage on Linux; dmg on macOS.
studio-pack: sandboxd pdfium studio-build ## Build the unpacked Studio app into apps/seshat-studio/release (quick check of the package)
	$(CARGO) build --release -p seshat-cli
	cd $(STUDIO_DIR) && node scripts/stage-host.mjs "$(HOST_RELEASE)" "$(SANDBOXD_BIN)" "$(PDFIUM_DIR)" && $(NPM) run --silent pack

studio-bundle: sandboxd pdfium studio-build ## Build the Studio installers into apps/seshat-studio/release
	$(CARGO) build --release -p seshat-cli
	cd $(STUDIO_DIR) && node scripts/stage-host.mjs "$(HOST_RELEASE)" "$(SANDBOXD_BIN)" "$(PDFIUM_DIR)" && $(NPM) run --silent dist

# 18.12: the PDF renderer's library (pdfium, BSD-3-Clause and Apache-2.0), from bblanchon/pdfium-binaries at a pinned release, for this
# machine's platform, into .cache/pdfium. Nothing is fetched when the library is already there.
pdfium: ## Fetch the pdfium library for this platform into .cache/pdfium (the installer ships it)
	@sh scripts/fetch-pdfium.sh $(PDFIUM_DIR)

sandboxd: ## Build the sandbox sidecar (release)
	cd $(SANDBOXD_DIR) && $(CARGO) build --release

# The host as a server on 127.0.0.1:$(WEB_HOST_PORT) with a fixed token and its own data folder (.cache/web-data), and Vite in
# the foreground. Ctrl+C stops both; make stop does too if the terminal was closed.
dev-web: ## The host over HTTP + the page in a browser (http://localhost:5188): work on the page and the routes
	@test -d $(STUDIO_DIR)/node_modules || { echo "no node_modules: make studio-install"; exit 1; }
	$(CARGO) build -p seshat-cli
	@mkdir -p $(RUN_DIR) $(WEB_DATA)
	@printf "\033[36m[dev-web]\033[0m host http://127.0.0.1:$(WEB_HOST_PORT), page http://localhost:$(STUDIO_PORT)\n"
	@SESHAT_SERVE_TOKEN=$(WEB_TOKEN) target/debug/seshat-rs$(EXE) serve --addr 127.0.0.1:$(WEB_HOST_PORT) --data-dir "$(WEB_DATA)" & \
	  echo $(PID_OF) > $(RUN_DIR)/host.pid; \
	  trap '$(call STOP_PID,$(RUN_DIR)/host.pid); rm -f $(RUN_DIR)/host.pid' EXIT INT TERM; \
	  cd $(STUDIO_DIR) && VITE_BACKEND=http://127.0.0.1:$(WEB_HOST_PORT) VITE_BACKEND_TOKEN=$(WEB_TOKEN) $(NPM) run --silent web
