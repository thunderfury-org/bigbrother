WEB_DIR := web
WEB_DEPS := $(WEB_DIR)/package.json $(WEB_DIR)/pnpm-lock.yaml $(WEB_DIR)/pnpm-workspace.yaml $(WEB_DIR)/.npmrc
WEB_DEPS_STAMP := $(WEB_DIR)/node_modules/.deps-stamp
WEB_CONFIGS := $(WEB_DIR)/index.html $(WEB_DIR)/svelte.config.js $(WEB_DIR)/tsconfig.json $(WEB_DIR)/tsconfig.node.json $(WEB_DIR)/vite.config.ts
WEB_SOURCES := $(shell find $(WEB_DIR)/src $(WEB_DIR)/public -type f ! -name '*.test.ts' 2>/dev/null)
WEB_DIST_INDEX := $(WEB_DIR)/dist/index.html

.PHONY: build-web build build-release clean fmt lint test setup-hooks changelog release release-tag

$(WEB_DEPS_STAMP): $(WEB_DEPS)
	cd $(WEB_DIR) && pnpm install --frozen-lockfile && touch node_modules/.deps-stamp

$(WEB_DIST_INDEX): $(WEB_DEPS_STAMP) $(WEB_CONFIGS) $(WEB_SOURCES)
	cd $(WEB_DIR) && pnpm build

build-web: $(WEB_DEPS_STAMP)
	cd $(WEB_DIR) && pnpm build

build: $(WEB_DIST_INDEX)
	cargo build

build-release: $(WEB_DIST_INDEX)
	cargo build -r

clean:
	cargo clean
	rm -rf $(WEB_DIR)/dist $(WEB_DIR)/node_modules

fmt:
	cargo fmt --all

lint:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings -D clippy::await_holding_lock
	tools/check_arch.sh
	cd $(WEB_DIR) && pnpm check

test:
	cargo test --workspace
	cd $(WEB_DIR) && pnpm test

setup-hooks:
	mkdir -p .git/hooks
	ln -sf ../../tools/git-hooks/pre-commit .git/hooks/pre-commit

# Preview the changelog for the next release (requires git-cliff)
changelog:
	git cliff --bump --unreleased

# Prepare a release PR. Usage: make release VERSION=0.2.0
release:
	tools/release.sh $(VERSION)

# After the release PR is merged. Usage: make release-tag VERSION=0.2.0
release-tag:
	tools/release.sh --tag $(VERSION)
