# The word after `make version` or `make typst-version` is the new version, not a target.
ifneq ($(filter version typst-version,$(firstword $(MAKECMDGOALS))),)
NEW_VERSION := $(word 2,$(MAKECMDGOALS))
$(eval $(NEW_VERSION):;@:)
endif
CLI_VERSION = $(shell sed -n 's/^version = "\(.*\)"$$/\1/p' Cargo.toml)
TYPST_VERSION = $(shell sed -n 's/^version = "\(.*\)"$$/\1/p' typst/typst.toml)

TESTS ?=
ARGS ?=

.PHONY: version typst-version check test lint fix docs docs-serve

# `make version` prints the CLI version; `make version 1.0.0` sets it in Cargo.toml and Cargo.lock.
version:
ifeq ($(NEW_VERSION),)
	@echo '$(CLI_VERSION)'
else
	@echo '$(NEW_VERSION)' | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo 'usage: make version [x.y.z]'; exit 2; }
	perl -pi -e 's/^version = "\Q$(CLI_VERSION)\E"$$/version = "$(NEW_VERSION)"/' Cargo.toml
	cargo update --workspace --quiet
endif

# `make typst-version` prints the Typst package's version, which is separate from the CLI's;
# `make typst-version 0.2.0` sets it in typst/typst.toml and every `@preview/sortes:<version>`
# import in the code and docs.
typst-version:
ifeq ($(NEW_VERSION),)
	@echo '$(TYPST_VERSION)'
else
	@echo '$(NEW_VERSION)' | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$$' || { echo 'usage: make typst-version [x.y.z]'; exit 2; }
	perl -pi -e 's/^version = "\Q$(TYPST_VERSION)\E"$$/version = "$(NEW_VERSION)"/' typst/typst.toml
	git grep -lF '@preview/sortes:$(TYPST_VERSION)' | xargs perl -pi -e 's{\@preview/sortes:\Q$(TYPST_VERSION)\E}{\@preview/sortes:$(NEW_VERSION)}g'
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
