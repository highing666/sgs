.PHONY: gen-ts check-sandbox check-fast test-e2e check-e2e check-deep build-release worktree-setup worktree-add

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
	@if grep -rnE '\.(relocate_card_raw|pin_to_draw_pile_top)\(' crates/sgs-core/src/engine/skills/; then \
		echo "ERROR: engine/skills/ must route zone changes through push_move_cards (02-core-engine §2.3)" >&2; \
		exit 1; \
	fi
	@if grep -rnE '(^|[^打])出(杀|【杀】|闪|【闪】)|自损|失血|掉血' web/src/i18n/ web/src/table/ web/src/components/; then \
		echo "ERROR: web UI strings violate GLOSSARY.md terms (use 使用/打出 and 失去体力)" >&2; \
		exit 1; \
	fi
	@if grep -nE 'sgs-worktrees|file:.*worktree' web/package-lock.json; then \
		echo "ERROR: web/package-lock.json contains worktree paths (run npm install in main workspace)" >&2; \
		exit 1; \
	fi
	@if awk '/^mod tests \{/{exit} {print NR ":" $$0}' crates/sgs-server/src/room_core.rs | grep -vE '^[0-9]+:[[:space:]]*//' | grep -E '(^|[^[:alnum:]_])(tokio|axum|sgs_core|sgs_ai)::|std::fs'; then \
		echo "ERROR: room_core.rs must stay pure and synchronous (no tokio/axum/sgs_core/sgs_ai/std::fs)" >&2; \
		exit 1; \
	fi
	@if grep -rn 'GameState' crates/sgs-ai/src/ | grep -vE ':[0-9]+:[[:space:]]*//'; then \
		echo "ERROR: sgs-ai must not reference GameState (ADR-0002 / ADR-0006 zero-cheating isolation)" >&2; \
		exit 1; \
	fi
	@if grep -rnE 'GeneralId\([0-9]+\)' crates/sgs-ai/src/ | grep -vE ':[0-9]+:[[:space:]]*//'; then \
		echo "ERROR: sgs-ai must not hardcode raw GeneralId(n) literals (ADR-0005; use general_def/skill_meta)" >&2; \
		exit 1; \
	fi
	@if grep -rnE 'allow\(.*too_many_arguments' crates/sgs-ai/src/; then \
		echo "ERROR: sgs-ai must not suppress clippy::too_many_arguments (bundle parameter clumps into structs)" >&2; \
		exit 1; \
	fi
	cargo clippy -p sgs-core --lib -- -D warnings
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy --workspace --all-targets --all-features -- -D warnings
	cargo test --workspace --exclude sgs-server
	cargo check -p sgs-server --features ts-rs --tests
	cargo test -p sgs-server --all-features --lib
	cd web && npm run typecheck && npm run test && npm run build

check-fast: check-sandbox
	cargo test -p sgs-server

test-e2e:
	cd web && npm run test:e2e

check-e2e:
	cd web && npm run build
	cargo build -p sgs-server
	$(MAKE) test-e2e

check-deep:
	cargo test --workspace --all-features
	cargo test --release -p sgs-ai --test tactical_puzzles -- --ignored --nocapture
	cargo run --release -p sgs-sim -- smoke
	cargo run --release -p sgs-sim -- smoke --policy heuristic --games 100
	cargo run --release -p sgs-sim -- smoke --policy ismcts --preset fast --games 32 --sims 128
	$(MAKE) check-e2e

build-release:
	$(MAKE) gen-ts
	cd web && npm run typecheck && npm run test && npm run build
	SGS_REQUIRE_WEB_DIST=1 cargo build --release -p sgs-server

# Create a shared git worktree under /tmp/sgs-worktrees/<NAME> (writable by all
# subagent sandboxes) and symlink web/node_modules.
# Usage: make worktree-add NAME=m3-1 BRANCH=feat/m3-1 [BASE=HEAD]
WORKTREE_ROOT ?= /tmp/sgs-worktrees
worktree-add:
	@if [ -z "$(NAME)" ] || [ -z "$(BRANCH)" ]; then \
		echo "usage: make worktree-add NAME=<dir-name> BRANCH=<new-branch> [BASE=HEAD]" >&2; \
		exit 1; \
	fi
	@mkdir -p "$(WORKTREE_ROOT)"
	git worktree add -b "$(BRANCH)" "$(WORKTREE_ROOT)/$(NAME)" "$(or $(BASE),HEAD)"
	$(MAKE) -C "$(WORKTREE_ROOT)/$(NAME)" worktree-setup

# Symlink main workspace's web/node_modules and APFS-clone target/ into a git worktree so
# web checks run without `npm ci` and Rust builds skip cold dependency compiles with zero lock contention.
worktree-setup:
	@common_dir=$$(git rev-parse --git-common-dir); \
	main_root=$$(cd "$$common_dir/.." && pwd); \
	if [ ! -e web/node_modules ]; then \
		if [ -d "$$main_root/web/node_modules" ]; then \
			ln -s "$$main_root/web/node_modules" web/node_modules; \
			echo "linked web/node_modules -> $$main_root/web/node_modules"; \
		else \
			echo "main workspace web/node_modules not found; run 'npm --prefix web ci'" >&2; \
			exit 1; \
		fi; \
	fi; \
	if [ ! -e target ] && [ -d "$$main_root/target" ] && [ "$$(uname -s)" = "Darwin" ]; then \
		if cp -c -p -R "$$main_root/target" target 2>/dev/null; then \
			echo "APFS-cloned target/ <- $$main_root/target"; \
		else \
			rm -rf target; \
		fi; \
	fi
