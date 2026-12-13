# Cleaning, by level, and what is heavy.
#
# Nothing here touches your real data: not ~/.seshat-rs (sessions of seshat-rs chat), not the app data folder of Seshat Studio,
# not the repository's sources. Only what a build or a dev run created and can recreate.
#
#   clean-cache  the throwaway data and ids of make dev-web / studio-dev (.cache/), Studio's dist/ and Vite cache
#   clean        = clean-cache + the build output of the Rust workspace's debug profile and Studio's debug build (kept: dependencies' downloads)
#   clean-deps   Studio's node_modules (npm ci brings it back)
#   clean-target the whole target/ of the workspace (a full rebuild takes long)
#   clean-all    everything above
# Levels that cost a long rebuild ask first; FORCE=1 skips the question (CI, scripts).

FORCE ?=

# CONFIRM,<what>: stops unless the answer is y (or FORCE=1). Reads from the terminal.
define CONFIRM
	@if [ -n "$(FORCE)" ]; then :; else \
	  printf "$(1) Continue? [y/N] "; read ans; \
	  [ "$$ans" = "y" ] || [ "$$ans" = "Y" ] || { echo "cancelled."; exit 1; }; \
	fi
endef

# SIZE,<path>: the size of a folder, or "-" when it is not there.
define SIZE
$$([ -e "$(1)" ] && du -sh "$(1)" 2>/dev/null | cut -f1 || echo -)
endef

.PHONY: disk-usage clean clean-cache clean-studio-data clean-deps clean-target clean-all dev-reset

disk-usage: ## What takes disk space here and the clean level that frees it (slow on a big target/)
	@printf "\n  \033[1mDisk usage\033[0m\n\n"
	@printf "  %-34s %8s   %s\n" "target/ (workspace)"            "$(call SIZE,$(ROOT)/target)"               "make clean-target"
	@printf "  %-34s %8s   %s\n" "Studio node_modules/"           "$(call SIZE,$(STUDIO_DIR)/node_modules)"   "make clean-deps"
	@printf "  %-34s %8s   %s\n" "Studio dist/"                   "$(call SIZE,$(STUDIO_DIR)/dist)"           "make clean-cache"
	@printf "  %-34s %8s   %s\n" ".cache/ (dev data, ids)"        "$(call SIZE,$(CACHE_DIR))"                 "make clean-cache"
	@printf "\n  Never cleaned: ~/.seshat-rs and the app data folder of Seshat Studio (your sessions, keys, settings).\n\n"

clean-studio-data: ## Empty the throwaway Studio data folder (.cache/studio-data)
	@rm -rf "$(CACHE_DIR)/studio-data"
	@mkdir -p "$(CACHE_DIR)/studio-data"

clean-cache: stop ## Remove the dev data and process ids (.cache/), Studio's dist/ and Vite cache
	@rm -rf "$(CACHE_DIR)" "$(STUDIO_DIR)/dist" "$(STUDIO_DIR)/node_modules/.vite"
	@printf "\033[32m[clean]\033[0m cache removed.\n"

clean: clean-cache ## Remove the debug build output of the workspace and Studio (dependencies stay in the cargo registry)
	$(call CONFIRM,This removes target/debug: the next build recompiles every crate.)
	@rm -rf "$(ROOT)/target/debug"
	@printf "\033[32m[clean]\033[0m debug builds removed.\n"

clean-deps: ## Remove the node_modules of Studio (make studio-install restores them)
	$(call CONFIRM,This removes apps/seshat-studio/node_modules.)
	@rm -rf "$(STUDIO_DIR)/node_modules"
	@printf "\033[32m[clean]\033[0m node_modules removed.\n"

clean-target: stop ## Remove the whole target/ of the workspace (a full rebuild is long)
	$(call CONFIRM,This removes target/: the workspace takes many minutes to rebuild.)
	@rm -rf "$(ROOT)/target"
	@printf "\033[32m[clean]\033[0m target folders removed.\n"

clean-all: clean-cache clean-deps clean-target ## Everything above (asks once per heavy level)
	@printf "\033[32m[clean]\033[0m all clean.\n"

# Back to a state like a fresh clone with the dependencies installed: the dev data goes, the builds stay.
dev-reset: clean-cache ## Reset the dev data (.cache/) and Studio's dist/, keep every build
	@printf "\033[32m[reset]\033[0m dev data reset.\n"
