.PHONY: gen-ts check-fast check-deep build-release

gen-ts:
	cargo run -p sgs-server --features ts-rs --bin gen_ts

check-fast:
	cargo fmt --all -- --check
	@if cargo tree -p sgs-core --prefix none | grep -q '^tokio '; then \
		echo "ERROR: sgs-core must not depend on tokio" >&2; \
		exit 1; \
	fi
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy --workspace --all-targets --all-features -- -D warnings
	cargo test --workspace
	cargo test -p sgs-server --features ts-rs --lib
	cd web && npm run typecheck && npm run build

check-deep:
	cargo test --workspace --all-features
	cargo run --release -p sgs-sim -- smoke

build-release:
	$(MAKE) gen-ts
	cd web && npm run typecheck && npm run build
	SGS_REQUIRE_WEB_DIST=1 cargo build --release -p sgs-server
