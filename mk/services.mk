# Local services for live tests (Docker). Nothing here runs in `make check`.

SEARXNG_COMPOSE := docker compose -f scripts/searxng/docker-compose.yml

.PHONY: searxng-up searxng-down

searxng-up: ## Start a local SearXNG for the searxng provider: http://localhost:8888 open, :8889 behind a login (seshat / seshat-test)
	@$(SEARXNG_COMPOSE) up -d
	@printf "\033[32m[searxng]\033[0m SEARXNG_BASE_URL=http://localhost:8888 (open) or :8889 with SEARXNG_USER=seshat SEARXNG_PASSWORD=seshat-test\n"

searxng-down: ## Stop the local SearXNG
	@$(SEARXNG_COMPOSE) down
