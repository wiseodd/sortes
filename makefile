# The word after `make version` is the new version, not a target.
ifeq (version,$(firstword $(MAKECMDGOALS)))
NEW_VERSION := $(word 2,$(MAKECMDGOALS))
OLD_VERSION := $(shell sed -n 's/^version = "\(.*\)"$$/\1/p' Cargo.toml)
$(eval $(NEW_VERSION):;@:)
endif

TESTS ?=
ARGS ?=

.PHONY: version check test lint fix docs docs-serve

# `make version` prints the version; `make version 1.0.0` sets it in Cargo.toml, Cargo.lock,
# the Typst package, and every `sortes:<version>` import in the code and docs.
version:
ifeq ($(NEW_VERSION),)
	@echo '$(OLD_VERSION)'
else
	@echo '$(NEW_VERSION)' | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo 'usage: make version [x.y.z]'; exit 2; }
	perl -pi -e 's/^version = "\Q$(OLD_VERSION)\E"$$/version = "$(NEW_VERSION)"/' Cargo.toml typst/typst.toml
	git grep -lF -e 'sortes:$(OLD_VERSION)' -e 'sortes/$(OLD_VERSION)' | xargs perl -pi -e 's{sortes([:/])\Q$(OLD_VERSION)\E}{sortes$${1}$(NEW_VERSION)}g'
	cargo update --workspace --quiet
endif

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
