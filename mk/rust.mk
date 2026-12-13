# Build, quality and run of the Rust workspace.
#
# The quality targets take P=<crate> (make test P=seshat-host). With nothing given they cover the whole workspace.
# `check` is the validation of AGENTS.md and the CI (cargo xtask check): every crate, all features.

.PHONY: build build-release run fmt fmt-check lint test doc doc-open check ci

build: ## Build the workspace (debug, default features: no window)
	$(CARGO) build $(PKG)

build-release: ## Build the command line in release mode (target/release/seshat-rs)
	$(CARGO) build --release -p seshat-cli

# make run ARGS="chat", make run ARGS="serve --addr 127.0.0.1:8190", make run ARGS="--provider scripted what is here?"
run: ## Run seshat-rs with ARGS="..." (make run ARGS=chat)
	$(CARGO) run -p seshat-cli -- $(ARGS)

fmt: ## Format the code (make fmt P=<crate> for one crate)
	$(CARGO) fmt $(if $(P),-p $(P),--all)

fmt-check: ## Check the format without changing anything
	$(CARGO) fmt $(if $(P),-p $(P),--all) -- --check

lint: ## Clippy with warnings as errors, all targets, default features
	$(CARGO) clippy $(PKG) --all-targets -- -D warnings

test: ## Run the tests (make test P=<crate>, make test P=<crate> ARGS=<name of a test>)
	$(CARGO) test $(PKG) $(if $(ARGS),-- $(ARGS))

doc: ## Build the documentation with warnings as errors (broken links fail)
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc $(PKG) --no-deps

doc-open: ## Build the documentation and open it
	$(CARGO) doc $(PKG) --no-deps --open

check: ## The validation of AGENTS.md and the CI: format, clippy, test, doc, all features
	$(CARGO) xtask check

ci: check studio-typecheck studio-test ## What the CI runs: check, plus the type check and the tests of Seshat Studio's page
