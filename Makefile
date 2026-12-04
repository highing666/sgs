.PHONY: gen-ts check-fast check-deep build-release

gen-ts:
	cargo test -p sgs-server --features ts-rs --lib protocol::ts_export_tests::export_protocol_ts -- --ignored --exact

check-fast:
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
	cd web && npm run typecheck && npm run build

check-deep:
	cargo test --workspace --all-features
	cargo run --release -p sgs-sim -- smoke

build-release:
	$(MAKE) gen-ts
	cd web && npm run typecheck && npm run build
	SGS_REQUIRE_WEB_DIST=1 cargo build --release -p sgs-server
