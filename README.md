<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/public/sortes-dark.svg">
    <img alt="sortes" src="docs/public/sortes-light.svg" height="64">
  </picture>
</p>

<p align="center">Question banks in Typst, sampled into exams with balanced versions</p>

<p align="center">
  <a href="docs/src/content/docs/index.md"><img alt="Docs: Guide" src="https://img.shields.io/badge/docs-guide-171717?style=for-the-badge"></a>
  <a href="docs/src/content/docs/reference.md"><img alt="Reference" src="https://img.shields.io/badge/reference-171717?style=for-the-badge"></a>
  <br>
  <img alt="Typst 0.14+" src="https://img.shields.io/badge/typst-0.14%2B-555555?style=for-the-badge&logo=typst&logoColor=white">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-555555?style=for-the-badge"></a>
</p>

## Installation

Install [`uv`](https://docs.astral.sh/uv/#installation) and [Typst](https://github.com/typst/typst#installation).
Then:

```bash
uv tool install sortes
```

`cargo install sortes` works too.
sortes runs on macOS (Apple silicon) and Linux (amd64, arm64).
On Windows, use WSL.

## Usage

Create a course and its first term:

```bash
sortes init exams
cd exams
sortes term W2027
```

This creates `bank.typ`, the question bank, and `W2027/midterm.typ`, an example exam.
Both are ordinary Typst files: preview them in your editor, with `exams` as the project root.

A question in the bank looks like this:

```typst
#import "@local/sortes:0.1.0": *

= Supervised Learning and Regression <regression>

#q(<supervised-def>)[
  What is supervised learning?
  - Minimizing a function given data
  - #correct[Approximating the function $bold(x) |-> y$ from labelled data]
  - Learning without labels
]
```

An exam uses your own template and asks for questions by section or by ID:

```typst
#import "@local/sortes:0.1.0": *

#show: sortes.with(
  bank: include "../bank.typ",
  lock: json("sortes.lock"),
  title: "Midterm",
  versions: 2,
  points: 20,
)

#draw(<regression>, 3)
#pick(<normal-eq-derive>)
```

Then:

```bash
sortes build W2027/midterm.typ
```

The first build draws the questions and records them in `W2027/sortes.lock`.
Later builds keep them.
The PDFs go to `W2027/PDFs`: `midterm-A.pdf`, `midterm-B.pdf` and their `-sol` solutions.

More info: [docs/src/content/docs/index.md](docs/src/content/docs/index.md)

## Development

```bash
make check   # fmt, clippy, tests (tests need typst)
make docs    # build the docs site into docs/dist
```
