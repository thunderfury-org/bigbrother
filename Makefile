WEB_DIR := web

build-web:
	cd $(WEB_DIR) && pnpm install --frozen-lockfile && pnpm build

build: build-web
	cargo build

build-release: build-web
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
