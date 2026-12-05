.PHONY: gen-ts check-sandbox check-fast check-deep build-release worktree-setup

# Default macOS CommandLineTools paths when running inside a sandbox where
# /var/db/xcode_select_link is unreadable. No-op on Linux CI or custom toolchains.
ifeq ($(shell uname -s),Darwin)
ifneq ($(wildcard /Library/Developer/CommandLineTools/SDKs/MacOSX.sdk),)
export DEVELOPER_DIR ?= /Library/Developer/CommandLineTools
export SDKROOT ?= /Library/Developer/CommandLineTools/SDKs/MacOSX.sdk
endif
endif

gen-ts:
	cargo run -p sgs-server --features ts-rs --bin gen_ts

check-sandbox:
	cargo fmt --all -- --check
	@if cargo tree -p sgs-core --prefix none | grep -q '^tokio '; then \
		echo "ERROR: sgs-core must not depend on tokio" >&2; \
		exit 1; \
	fi
	cargo clippy -p sgs-core --lib -- -D warnings
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy --workspace --all-targets --all-features -- -D warnings
	cargo test --workspace --exclude sgs-server
	cargo test -p sgs-server --features ts-rs --lib
	cargo test -p sgs-server --all-features --lib
	cd web && npm run typecheck && npm run build

check-fast: check-sandbox
	cargo test -p sgs-server

check-deep:
	cargo test --workspace --all-features
	cargo run --release -p sgs-sim -- smoke

build-release:
	$(MAKE) gen-ts
	cd web && npm run typecheck && npm run build
	SGS_REQUIRE_WEB_DIST=1 cargo build --release -p sgs-server

# Symlink main workspace's web/node_modules into a git worktree so web checks run without `npm ci`.
worktree-setup:
	@if [ ! -e web/node_modules ]; then \
		common_dir=$$(git rev-parse --git-common-dir); \
		main_root=$$(cd "$$common_dir/.." && pwd); \
		if [ -d "$$main_root/web/node_modules" ]; then \
			ln -s "$$main_root/web/node_modules" web/node_modules; \
			echo "linked web/node_modules -> $$main_root/web/node_modules"; \
		else \
			echo "main workspace web/node_modules not found; run 'npm --prefix web ci'" >&2; \
			exit 1; \
		fi; \
	fi
