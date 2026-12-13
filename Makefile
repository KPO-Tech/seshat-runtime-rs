# Seshat Runtime (Rust) - development Makefile
#
#   make setup          -> first-time setup (toolchain check, Rust dependencies, Seshat Studio's Node dependencies)
#   make check          -> the validation of AGENTS.md: format, clippy, tests and docs of the whole workspace (cargo xtask check)
#   make test P=<crate> -> the tests of one crate (make lint, make doc and make fmt take P=<crate> too)
#   make run ARGS=...   -> seshat-rs, the command line (make run ARGS="chat", ARGS="serve")
#   make dev-web        -> the host over HTTP (seshat-rs serve) and Seshat Studio's page in a browser, to work on the page and the routes
#   make studio-dev     -> Seshat Studio in its Electron window, the host beside it (STUDIO_FRESH=1 starts as a brand new install)
#   make studio-build   -> the page built into apps/seshat-studio/dist
#   make disk-usage     -> what is heavy here, and the `make clean-*` that removes it
#
# The recipes are split by subject in mk/: shell.mk (Windows shell), rust.mk (build, quality, run), studio.mk (Seshat Studio),
# clean.mk (clean levels). Works from PowerShell, cmd or Git Bash on Windows (see shell.mk).

include mk/shell.mk

ROOT            := $(CURDIR)
CARGO           ?= cargo
NPM             ?= npm
# Everything this Makefile writes outside target/ and node_modules/ is under .cache/ (ignored by git): the data of make dev-web
# and make studio-dev, the process ids make stop reads.
CACHE_DIR       ?= $(ROOT)/.cache
RUN_DIR         := $(CACHE_DIR)/run

STUDIO_DIR      := $(ROOT)/apps/seshat-studio

# One crate (make test P=seshat-host), or the whole workspace. A crate of this repository only: `-p` also accepts a dependency.
P               ?=
PKG             := $(if $(P),-p $(P),--workspace)
# The packages of the workspace, from the members of Cargo.toml (the folder name is the package name).
WORKSPACE_PKGS  := $(notdir $(shell sed -n 's/^members = \[\(.*\)\]/\1/p' Cargo.toml | tr -d '"' | tr ',' ' '))

.PHONY: help setup doctor stop

.DEFAULT_GOAL := help

help: ## Show the available targets
	@printf "\n  \033[1mSeshat Runtime - make targets\033[0m\n\n"
	@grep -hE '^[a-zA-Z0-9_-]+:.*?## .*$$' $(MAKEFILE_LIST) \
	  | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-20s\033[0m %s\n", $$1, $$2}'
	@printf "\n  Variables: P=<crate>  ARGS=\"...\"  STUDIO_FRESH=1  FORCE=1 (skip the question of a heavy clean)\n\n"

include mk/rust.mk
include mk/studio.mk
include mk/clean.mk
include mk/services.mk

# Setup

setup: doctor ## First-time setup: check the tools, fetch the Rust dependencies, install Seshat Studio's Node dependencies
	@$(CARGO) fetch --locked
	@$(MAKE) --no-print-directory studio-install
	@printf "\033[32m[setup]\033[0m done: make check to see the workspace is green, make dev-web to work on Studio.\n"

doctor: ## Show the tools this project uses, and which one is missing
	@ok=1; \
	for tool in rustc cargo node npm git; do \
	  if command -v $$tool >/dev/null 2>&1; then printf "  \033[32mok\033[0m   %-8s %s\n" $$tool "$$($$tool --version 2>&1 | head -1)"; \
	  else printf "  \033[31mMISSING\033[0m %s\n" $$tool; ok=0; fi; \
	done; \
	printf "  toolchain pinned by rust-toolchain.toml: %s\n" "$$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"; \
	[ $$ok = 1 ] || { echo "install what is missing, then make setup."; exit 1; }

# Stops what make dev-web and make studio-dev started (their process ids are in .cache/run), and nothing else: no program is
# stopped by name, so your own Seshat, Node or browser windows are never touched.
stop: ## Stop the programs started by make dev-web and make studio-dev
	@for f in $(RUN_DIR)/*.pid; do \
	  [ -f "$$f" ] || continue; \
	  if $(call STOP_PID,"$$f"); then printf "\033[32m[stop]\033[0m stopped %s (%s)\n" "$$(basename "$$f" .pid)" "$$(cat "$$f")"; fi; \
	  rm -f "$$f"; \
	done; true
