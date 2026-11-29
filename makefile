TESTS ?=
ARGS ?=

.PHONY: check test lint fix docs docs-serve

# Integration tests (tests/cli.rs) need `typst` on PATH and skip without it;
# SORTES_REQUIRE_TYPST=1 (set in CI) makes that a failure.
# Examples:
#   make test
#   make test TESTS=given_exam
#   make test ARGS='--test cli'
test:
	cargo test --locked $(ARGS) $(TESTS)

lint:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings

# Apply clippy's fixes, then format (order matters).
fix:
	-cargo clippy --fix --allow-dirty --allow-staged --all-targets
	cargo fmt

# The same gate CI runs.
check: lint test

# The docs site (Astro Starlight) lives in docs/ and builds with Bun into docs/dist.
docs:
	cd docs && bun install --frozen-lockfile && bun run build

# Live preview at http://localhost:4321.
docs-serve:
	cd docs && bun install --frozen-lockfile && bun run dev
