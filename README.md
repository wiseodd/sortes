<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://sortes.kristia.de/sortes-dark.svg">
    <img alt="sortes" src="https://sortes.kristia.de/sortes-light.svg" height="64">
  </picture>
</p>

<p align="center">Exam sampler for Typst. Sortes (SOR-tays) is Latin for random draws.</p>

<p align="center">
  <a href="https://sortes.kristia.de"><img alt="Docs: Guide" src="https://img.shields.io/badge/docs-guide-171717?style=for-the-badge"></a>
  <a href="https://sortes.kristia.de/reference/"><img alt="References" src="https://img.shields.io/badge/references-171717?style=for-the-badge"></a>
  <br>
  <img alt="Typst 0.14+" src="https://img.shields.io/badge/typst-0.14%2B-555555?style=for-the-badge&logo=typst&logoColor=white">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-555555?style=for-the-badge"></a>
</p>

## Installation

With [Homebrew](https://brew.sh), which also installs Typst:

```bash
brew install wiseodd/tap/sortes
```

Or install [Typst](https://github.com/typst/typst#installation) and [`uv`](https://docs.astral.sh/uv/#installation), then:

```bash
uv tool install sortes
```

sortes runs on macOS (Apple silicon) and Linux (x86, ARM).
On Windows, use WSL.

## Usage

Create a course (replace `<course>` with your course name) and a term inside it (replace `<term>` with e.g. `W2027`):

```bash
sortes init <course>
cd <course>
sortes term <term>
```

This will create a directory called `<course>` with `bank.typ` and `typst.toml` inside, and an empty term directory `<term>`.
`bank.typ` is your question bank, and it has a few example questions to start from.
A question looks like this:

```typst
#import "@preview/sortes:0.1.0": *

= Supervised Learning and Regression <regression>

#q(<supervised-def>)[
  What is supervised learning?
  - Minimizing a function given data
  - #correct[Approximating the function $bold(x) |-> y$ from labeled data]
  - Learning without labels
]
```

Say, the term is `W2027` and you write an exam `midterm.typ` in it.
It uses your own template and asks for questions by section or by ID:

```typst
#import "@preview/sortes:0.1.0": *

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

Both are ordinary Typst files, so you can preview them in your editor, with `<course>` as the project root.
Then:

```bash
sortes build W2027/midterm.typ
```

In `W2027/PDFs`, it will output `midterm-A.pdf` and `midterm-B.pdf`, and their solutions `midterm-A-sol.pdf` and `midterm-B-sol.pdf`.
Print the former.
The questions it drew are recorded in `W2027/sortes.lock`, so building again gives the same exam.
Commit it with your exams.

More info: <https://sortes.kristia.de>

## Development

```bash
make check   # fmt, clippy, tests (tests need typst)
make docs    # build the docs site into docs/dist
```
