# AGENTS.md

**sortes** turns a question bank written in Typst into exams: it draws
questions once into a lock file, shuffles balanced versions, and renders the
PDFs with the `typst` binary. Pre-1.0, but instructors rely on its lock files
and output, so treat both as stable.

## Where things are

- Design, plans and progress notes live outside this repo. Never put design
  notes, plans or local paths in the repo.
- `src/`: the `sortes` command (Rust, one binary, no library).
  - `main.rs`: the CLI (`init`, `term`, `build`).
  - `init.rs`: `sortes init` (course: `bank.typ`, `typst.toml`) and
    `sortes term` (term directory, empty `sortes.lock`).
  - `build.rs`: `sortes build`: past terms and given exams stay frozen,
    everything else draws once and keeps its draw. Also the key and points
    change reports and the ID rename guard.
  - `draw.rs`: drawing (within-term exclusion, past-term avoidance up to
    `repeats:`, oldest first), points, versions and answer-letter balance,
    keeping printed choice orders through edits.
  - `lock.rs`: the `sortes.lock` format and `today()` (local date).
  - `typst.rs`: running `typst` (`typst eval` on 0.15, falling back to
    `typst query` on 0.14), turning Typst errors into short messages.
  - `testing.rs`: builders for unit tests.
- `typst/`: the sortes Typst package, published on Typst Universe as
  `@preview/sortes`. It has its own version, separate from the CLI's:
  `make typst-version x.y.z` sets it and every import of it. A new version
  reaches users through a PR to typst/packages. The CLI reads what the
  package emits, so it has to keep working with published versions.
- `templates/`: what `init` writes.
- `tests/cli.rs`: end-to-end tests running the real binary and the real
  `typst` on temporary courses. Each has its own `TYPST_PACKAGE_PATH` holding
  this repo's `typst/` as `@preview/sortes`, so Typst never downloads it.
  Without `typst` on PATH they skip; `SORTES_REQUIRE_TYPST=1` (set in CI)
  makes that a failure. They must pass with Typst 0.14.x and 0.15.x.
- `docs/`: the docs site (Astro Starlight, built with Bun), deployed to
  <https://sortes.kristia.de> by Cloudflare Pages from `main`.
  Pages are in `docs/src/content/docs/`.

## Commands

```bash
make version     # print the CLI version; `make version 1.0.0` sets it
make typst-version  # the same for the Typst package and its imports
make check       # cargo fmt --check, clippy -D warnings, cargo test (the CI gate)
make test        # cargo test
make test TESTS=given_exam            # tests whose name contains given_exam
make test ARGS="--test cli"           # only the end-to-end tests
make lint        # fmt check + clippy
make fix         # clippy fixes, then cargo fmt
make docs        # build the docs site into docs/dist (needs Bun)
make docs-serve  # live preview at localhost:4321
```

## Rules

- **No silent fallbacks.** Bad input stops with an error. The `typst eval` to
  `typst query` fallback is designed behavior for Typst 0.14.
- **Errors name the thing at fault and the fix.** One line saying what is
  wrong (the question ID, file and line, the exam), then how to fix it, e.g.
  "<s> has 2 unused questions; #draw(<s>, 3) asks for 3.\nWrite 1 more, or
  draw fewer." Errors raised in `typst/lib.typ` start with `sortes: ` so
  `typst.rs` can strip Typst's noise.
- **Keep the lock format stable.** `sortes.lock` is a record of what students
  were given. Add fields only with `serde(default)`, never rename or remove
  one, and keep old locks readable. Bump `lock::FORMAT` only for a change
  old versions can't read.
- **Keep the settled behavior.** Within-term exclusion, past-term avoidance,
  frozen past terms and given exams, printed choice orders
  surviving edits, replacements taking slot, letter and points, permanent
  IDs: change these only on purpose, with tests.
- **Output wording is UX.** Messages were tuned with instructors; tests check
  them. Change them deliberately.
- **Tests first.** Every change comes with tests that fail before it.

## Style

- Default `rustfmt` settings. `cargo clippy -D warnings` is clean.
- Short functions, one named step each. Inside a function, group statements
  into paragraphs by meaning (set up, act, check; compute, write, report)
  with a blank line between them. Don't leave single lines on their own.
- Comments: short, plain, impersonal, and only where the code doesn't say it.
  No marketing words.
- American English spelling everywhere: code, comments, messages, docs
  ("labeled", "recognize", "behavior"). Say "directory", never "folder".

## Git

- Until v0.1 is released, commit straight to `main` and push, one commit per
  logical change. From v0.1 on, never commit to `main`: work on a branch off
  `main` and open one plain PR into `main`, one commit per logical change.
- Use plain conventional commit messages.
- No design notes or plans in the repo.
