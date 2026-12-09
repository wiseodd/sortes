//! End-to-end tests: the real `sortes` binary and the real `typst` on temporary
//! courses. Each course has its own TYPST_PACKAGE_PATH holding this repo's
//! Typst package as `@preview/sortes`, so Typst never downloads it.
//!
//! Without `typst` on PATH the tests that need it skip, unless
//! SORTES_REQUIRE_TYPST=1 (set in CI), which makes that a failure.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use serde_json::Value;

fn typst_ready() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    *READY.get_or_init(|| {
        let bin = std::env::var_os("SORTES_TYPST").unwrap_or_else(|| "typst".into());
        let ok = Command::new(bin)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());

        if !ok && std::env::var("SORTES_REQUIRE_TYPST").as_deref() == Ok("1") {
            panic!("`typst` isn't on PATH, and SORTES_REQUIRE_TYPST=1 requires it");
        }
        if !ok {
            eprintln!("skipping: `typst` isn't on PATH");
        }
        ok
    })
}

macro_rules! need_typst {
    () => {
        if !typst_ready() {
            return;
        }
    };
}

/// A temporary directory holding a course and its own Typst package path.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "sortes-cli-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );

        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();

        let d = Dir(std::fs::canonicalize(path).unwrap());
        let pkg = format!("packages/preview/sortes/{}", package_version());
        d.write(&format!("{pkg}/typst.toml"), MANIFEST);
        d.write(&format!("{pkg}/lib.typ"), include_str!("../typst/lib.typ"));
        d
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }

    fn edit(&self, rel: &str, from: &str, to: &str) {
        let text = self.read(rel);
        assert!(text.contains(from), "{from:?} isn't in {rel}");
        self.write(rel, &text.replacen(from, to, 1));
    }

    /// Delete question `id` from the course bank.
    fn remove_question(&self, id: &str) {
        let text = self.read("c/bank.typ");
        let start = text.find(&format!("#q(<{id}>)")).unwrap();
        let end = start + text[start..].find("\n]\n").unwrap() + 3;
        self.write("c/bank.typ", &format!("{}{}", &text[..start], &text[end..]));
    }

    fn lock(&self, rel: &str) -> Value {
        serde_json::from_str(&self.read(rel)).unwrap()
    }

    /// Compile `file` with plain `typst`, as someone without sortes would.
    fn typst_compile(&self, file: &str) -> Run {
        let bin = std::env::var_os("SORTES_TYPST").unwrap_or_else(|| "typst".into());
        let out = Command::new(bin)
            .args(["compile", file])
            .current_dir(&self.0)
            .env("TYPST_PACKAGE_PATH", self.path("packages"))
            .output()
            .unwrap();

        Run {
            ok: out.status.success(),
            err: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    /// Compile `file` to SVG with plain `typst` in this mode ("print" or
    /// "sol") and return the SVG.
    fn typst_svg(&self, file: &str, mode: &str) -> String {
        let bin = std::env::var_os("SORTES_TYPST").unwrap_or_else(|| "typst".into());
        let svg = format!("{file}.svg");
        let out = Command::new(bin)
            .args([
                "compile",
                "--input",
                &format!("sortes-mode={mode}"),
                file,
                &svg,
            ])
            .current_dir(&self.0)
            .env("TYPST_PACKAGE_PATH", self.path("packages"))
            .output()
            .unwrap();

        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        self.read(&svg)
    }

    /// Run sortes in `cwd` (relative to the directory).
    fn run_in(&self, cwd: &str, args: &[&str]) -> Run {
        self.run_with(cwd, args, &[])
    }

    fn run_with(&self, cwd: &str, args: &[&str], env: &[(&str, &str)]) -> Run {
        let out = Command::new(env!("CARGO_BIN_EXE_sortes"))
            .args(args)
            .current_dir(self.path(cwd))
            .env("TYPST_PACKAGE_PATH", self.path("packages"))
            .env("NO_COLOR", "1")
            .envs(env.iter().copied())
            .output()
            .unwrap();

        Run {
            ok: out.status.success(),
            err: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn run(&self, args: &[&str]) -> Run {
        self.run_in("", args)
    }

    /// Run sortes and expect it to succeed.
    fn ok(&self, args: &[&str]) -> String {
        let r = self.run(args);
        assert!(r.ok, "sortes {} failed:\n{}", args.join(" "), r.err);
        r.err
    }

    /// Run sortes and expect it to fail.
    fn fail(&self, args: &[&str]) -> String {
        let r = self.run(args);
        assert!(
            !r.ok,
            "sortes {} should have failed:\n{}",
            args.join(" "),
            r.err
        );
        r.err
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Run {
    ok: bool,
    err: String,
}

const MANIFEST: &str = include_str!("../typst/typst.toml");

/// The version of this repo's Typst package.
fn package_version() -> &'static str {
    MANIFEST
        .lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .and_then(|v| v.strip_suffix('"'))
        .unwrap()
}

/// The line that imports this repo's Typst package.
fn import() -> String {
    format!("#import \"@preview/sortes:{}\": *\n", package_version())
}

/// A bank with sections `(label, n)`: questions `<label>1`, `<label>2`, ...
/// with four choices each, the right one at a position that varies.
fn bank(sections: &[(&str, usize)]) -> String {
    let mut out = import();

    for (s, n) in sections {
        out.push_str(&format!("\n= Section {s} <{s}>\n"));
        for k in 1..=*n {
            out.push_str(&format!("\n#q(<{s}{k}>)[\n  What is item {k} of {s}?\n"));
            for (c, word) in ["first", "second", "third", "fourth"].iter().enumerate() {
                let choice = format!("{s}{k} {word} option");
                if c == k % 4 {
                    out.push_str(&format!("  - #correct[{choice}]\n"));
                } else {
                    out.push_str(&format!("  - {choice}\n"));
                }
            }
            out.push_str("]\n");
        }
    }

    out
}

/// A midterm over the starter bank: picks, draws and a `min:`.
const MIDTERM: &str = include_str!("midterm.typ");

/// An exam file with these `sortes.with` settings and body.
fn exam(settings: &str, body: &str) -> String {
    format!(
        "{}#show: sortes.with(\n  bank: include \"../bank.typ\",\n  lock: json(\"sortes.lock\"),\n  {settings}\n)\n{body}\n",
        import()
    )
}

/// A course `c` with this bank and an empty term `c/<term>`.
fn course(d: &Dir, bank_text: &str, term: &str) {
    d.ok(&["init", "c"]);
    d.write("c/bank.typ", bank_text);
    d.ok(&["term", &format!("c/{term}")]);
}

fn ids(lock: &Value, exam: &str) -> Vec<String> {
    lock["exams"][exam]["draws"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| {
            d.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
        })
        .collect()
}

/// Version `v`'s questions in printed order, as (id, perm).
fn printed(lock: &Value, exam: &str, v: &str) -> Vec<(String, Value)> {
    lock["exams"][exam]["versions"][v]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|b| b.as_array().unwrap().clone())
        .map(|p| (p["id"].as_str().unwrap().to_string(), p["perm"].clone()))
        .collect()
}

fn key(lock: &Value, exam: &str, v: &str) -> Vec<String> {
    lock["exams"][exam]["key"][v]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap().to_string())
        .collect()
}

/// The line of `needle` in `text`, counting from 1.
fn line_of(text: &str, needle: &str) -> usize {
    text.lines().position(|l| l.contains(needle)).unwrap() + 1
}

#[test]
fn init_and_term_scaffold_a_course() {
    let d = Dir::new();
    let out = d.ok(&["init", "c"]);
    assert!(
        out.contains("✔ bank.typ") && out.contains("✔ typst.toml"),
        "{out}"
    );
    assert!(out.contains("sortes term c/W2027"), "{out}");
    assert_eq!(d.read("c/bank.typ"), include_str!("../templates/bank.typ"));
    assert!(d.read("c/bank.typ").starts_with(&import()));

    d.write("c/bank.typ", "// mine\n");
    let out = d.ok(&["init", "c"]);
    assert!(out.contains("bank.typ already exists, left as is"), "{out}");
    assert_eq!(d.read("c/bank.typ"), "// mine\n");

    // A term is a directory with an empty lock; its exams are yours to write.
    let out = d.ok(&["term", "c/W2027"]);
    assert!(out.contains("✔ sortes.lock"), "{out}");
    assert!(out.contains("sortes build c/W2027/<exam>.typ"), "{out}");
    assert_eq!(
        d.lock("c/W2027/sortes.lock"),
        serde_json::json!({"sortes": 2, "exams": {}})
    );
    let files: Vec<_> = std::fs::read_dir(d.path("c/W2027")).unwrap().collect();
    assert_eq!(files.len(), 1);

    // The Typst package comes from Typst Universe; sortes installs nothing.
    assert!(!d.path("packages/local").exists());

    let out = d.fail(&["term", "elsewhere/W2027"]);
    assert!(
        out.contains("there's no course here (no bank.typ next to W2027).\n    Create one with:  sortes init <directory>"),
        "{out}"
    );
}

#[test]
fn build_errors_without_typst_or_exam() {
    let d = Dir::new();
    let out = d.fail(&["build", "nope.typ"]);
    assert!(out.contains("✘ there's no file nope.typ"), "{out}");

    d.ok(&["init", "c"]);
    d.ok(&["term", "c/W2027"]);
    d.write("c/W2027/midterm.typ", MIDTERM);
    let r = Command::new(env!("CARGO_BIN_EXE_sortes"))
        .args(["build", "c/W2027/midterm.typ"])
        .current_dir(&d.0)
        .env("TYPST_PACKAGE_PATH", d.path("packages"))
        .env("NO_COLOR", "1")
        .env("SORTES_TYPST", d.path("no-such-typst"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert!(!r.status.success());
    assert!(
        err.contains("sortes needs Typst, and `typst` isn't on your PATH."),
        "{err}"
    );
}

#[test]
fn builds_an_exam_and_rebuilds_without_changes() {
    need_typst!();
    let d = Dir::new();
    d.ok(&["init", "c"]);
    d.ok(&["term", "c/W2027"]);
    d.write("c/W2027/midterm.typ", MIDTERM);

    let out = d.ok(&["build", "c/W2027/midterm.typ"]);
    assert!(
        out.contains("Midterm · 9 questions · 2 versions · 20 points"),
        "{out}"
    );
    assert!(
        out.contains("✔ Drew <regression>, <classification> (seed "),
        "{out}"
    );

    for f in ["midterm-A", "midterm-B", "midterm-A-sol", "midterm-B-sol"] {
        assert!(
            d.path(&format!("c/W2027/PDFs/{f}.pdf")).is_file(),
            "{f}.pdf"
        );
    }

    let lock = d.read("c/W2027/sortes.lock");
    let v: Value = serde_json::from_str(&lock).unwrap();
    let points: f64 = v["exams"]["midterm"]["points"]
        .as_object()
        .unwrap()
        .values()
        .map(|p| p.as_f64().unwrap())
        .sum();
    assert_eq!(points, 20.0);
    assert_eq!(v["exams"]["midterm"]["points"]["normal-eq-derive"], 4.0);

    // From inside the term directory, nothing changes.
    let r = d.run_in("c/W2027", &["build", "midterm.typ"]);
    assert!(r.ok, "{}", r.err);
    assert!(
        r.err.contains("✔ Kept the draw in sortes.lock"),
        "{}",
        r.err
    );
    assert!(
        r.err.contains("PDFs/midterm-A.pdf, midterm-B.pdf\n"),
        "{}",
        r.err
    );
    assert!(
        !r.err.contains("Answer key changed") && !r.err.contains("Points changed"),
        "{}",
        r.err
    );
    assert_eq!(d.read("c/W2027/sortes.lock"), lock);

    // --redraw draws again, with the --seed given.
    d.ok(&[
        "build",
        "c/W2027/midterm.typ",
        "--redraw",
        "--seed",
        "12345",
    ]);

    let v = d.lock("c/W2027/sortes.lock");
    assert_eq!(v["exams"]["midterm"]["seed"], 12345);

    let again = d.ok(&[
        "build",
        "c/W2027/midterm.typ",
        "--redraw",
        "--seed",
        "12345",
    ]);
    assert!(again.contains("(seed 12345)"), "{again}");
    assert_eq!(
        d.lock("c/W2027/sortes.lock")["exams"]["midterm"]["draws"],
        v["exams"]["midterm"]["draws"]
    );
}

#[test]
fn not_an_exam() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "T");
    d.write("c/T/plain.typ", "Hello\n");
    let out = d.fail(&["build", "c/T/plain.typ"]);
    assert!(out.contains("this file isn't a sortes exam."), "{out}");
}

#[test]
fn rewording_keeps_the_draw_and_order() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 6)]), "T");
    d.write(
        "c/T/quiz.typ",
        &exam("versions: 2, date: \"2999-01-01\"", "#draw(<s>, 3)"),
    );

    d.ok(&["build", "c/T/quiz.typ"]);
    let before = d.lock("c/T/sortes.lock");
    let id = ids(&before, "quiz")[0].clone();

    // A reworded stem changes nothing in the lock's draw or order.
    d.edit(
        "c/bank.typ",
        &format!("What is item {} of s?", &id[1..]),
        "Which is the item?",
    );
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(out.contains("Kept the draw"), "{out}");

    let after = d.lock("c/T/sortes.lock");
    assert_eq!(
        after["exams"]["quiz"]["versions"],
        before["exams"]["quiz"]["versions"]
    );

    // A reworded choice keeps its printed place.
    d.edit(
        "c/bank.typ",
        &format!("{id} third option"),
        &format!("{id} third option, reworded"),
    );
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains(&format!(
            "Edited since the last build, kept the printed choice order: <{id}>"
        )),
        "{out}"
    );
    assert!(!out.contains("Answer key changed"), "{out}");

    let after = d.lock("c/T/sortes.lock");
    assert_eq!(
        after["exams"]["quiz"]["versions"],
        before["exams"]["quiz"]["versions"]
    );
    assert_eq!(
        after["exams"]["quiz"]["key"],
        before["exams"]["quiz"]["key"]
    );
}

#[test]
fn deleted_question_is_replaced_in_its_slot() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "T");
    d.write(
        "c/T/quiz.typ",
        &exam("versions: 3, points: 9", "#draw(<s>, 4)"),
    );

    d.ok(&["build", "c/T/quiz.typ"]);
    let before = d.lock("c/T/sortes.lock");
    let gone = before["exams"]["quiz"]["points"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, p)| p.as_f64() == Some(2.5))
        .map(|(id, _)| id.clone())
        .unwrap();
    d.remove_question(&gone);

    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(out.contains("✔ Drew <s> (1 new)"), "{out}");
    assert!(!out.contains("Points changed"), "{out}");

    let after = d.lock("c/T/sortes.lock");
    let new: Vec<String> = ids(&after, "quiz")
        .into_iter()
        .filter(|id| !ids(&before, "quiz").contains(id))
        .collect();
    assert_eq!(new.len(), 1);
    assert!(
        out.contains(&format!("✔ Replaced <{gone}> with <{}>", new[0])),
        "{out}"
    );
    assert_eq!(after["exams"]["quiz"]["points"][&new[0]], 2.5);

    for v in ["A", "B", "C"] {
        let (old, now) = (printed(&before, "quiz", v), printed(&after, "quiz", v));
        let slot = old.iter().position(|(id, _)| *id == gone).unwrap();
        assert_eq!(now[slot].0, new[0]);
        assert_eq!(key(&after, "quiz", v)[slot], key(&before, "quiz", v)[slot]);
        for k in (0..4).filter(|&k| k != slot) {
            assert_eq!(now[k], old[k]);
        }
    }
}

#[test]
fn moved_answer_before_the_exam_updates_the_key() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "T");
    d.write(
        "c/T/quiz.typ",
        &exam("date: \"2999-01-01\"", "#pick(<s1>, <s2>)"),
    );

    d.ok(&["build", "c/T/quiz.typ"]);
    let before = d.lock("c/T/sortes.lock");
    // s1's answer is its second choice; make it the third.
    d.edit(
        "c/bank.typ",
        "#correct[s1 second option]",
        "s1 second option",
    );
    d.edit(
        "c/bank.typ",
        "- s1 third option",
        "- #correct[s1 third option]",
    );
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains("Edited since the last build, kept the printed choice order: <s1>"),
        "{out}"
    );

    let after = d.lock("c/T/sortes.lock");
    assert_eq!(printed(&after, "quiz", "A"), printed(&before, "quiz", "A"));

    let perm = printed(&after, "quiz", "A")[0].1.clone();
    let at = perm
        .as_array()
        .unwrap()
        .iter()
        .position(|j| j == 2)
        .unwrap();
    let letter = ((b'A' + at as u8) as char).to_string();
    assert_eq!(key(&after, "quiz", "A")[0], letter);

    let was = &key(&before, "quiz", "A")[0];
    assert!(
        out.contains(&format!(
            "Answer key changed in version A: 1 {was}→{letter}"
        )),
        "{out}"
    );
}

#[test]
fn given_exam_is_frozen() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 6)]), "T");
    d.write(
        "c/T/quiz.typ",
        &exam(
            "versions: 2, date: \"2020-01-01\"",
            "#pick(<s1>)\n#draw(<s>, 2)",
        ),
    );

    d.ok(&["build", "c/T/quiz.typ"]);
    let lock = d.read("c/T/sortes.lock");
    std::fs::remove_dir_all(d.path("c/T/PDFs")).unwrap();
    let frozen =
        "✔ quiz was given on 2020-01-01, so it stays as recorded. Its PDFs are in c/T/PDFs.";

    // A bank fix doesn't reach it.
    d.edit(
        "c/bank.typ",
        "#correct[s1 second option]",
        "s1 second option",
    );
    d.edit(
        "c/bank.typ",
        "- s1 third option",
        "- #correct[s1 third option]",
    );
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(out.contains(frozen), "{out}");

    // Nor does an edit to the exam file.
    d.write(
        "c/T/quiz.typ",
        &exam("date: \"2020-01-01\"", "#draw(<s>, 3)"),
    );
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(out.contains(frozen), "{out}");

    let out = d.fail(&["build", "c/T/quiz.typ", "--redraw"]);
    assert!(
        out.contains("quiz was given on 2020-01-01, so it can't be drawn again.\n    To make a new exam from it, copy quiz.typ to a new name."),
        "{out}"
    );

    assert_eq!(d.read("c/T/sortes.lock"), lock);
    assert!(!d.path("c/T/PDFs").exists());
}

#[test]
fn resized_draw_keeps_its_questions() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "T");
    d.write("c/T/quiz.typ", &exam("", "#draw(<s>, 3)"));

    d.ok(&["build", "c/T/quiz.typ"]);
    let before = ids(&d.lock("c/T/sortes.lock"), "quiz");

    d.edit("c/T/quiz.typ", "#draw(<s>, 3)", "#draw(<s>, 5)");
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(out.contains("✔ Drew <s> (2 new)"), "{out}");

    let after = ids(&d.lock("c/T/sortes.lock"), "quiz");
    assert_eq!(after.len(), 5);
    assert!(before.iter().all(|id| after.contains(id)));
}

#[test]
fn exams_in_a_term_share_no_questions() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 6)]), "T");
    d.write("c/T/quiz.typ", &exam("", "#draw(<s>, 4)"));
    d.write("c/T/final.typ", &exam("", "#draw(<s>, 2)"));

    d.ok(&["build", "c/T/quiz.typ"]);
    d.ok(&["build", "c/T/final.typ"]);

    let lock = d.lock("c/T/sortes.lock");
    let (quiz, fin) = (ids(&lock, "quiz"), ids(&lock, "final"));
    assert!(fin.iter().all(|id| !quiz.contains(id)));

    d.write("c/T/extra.typ", &exam("", "#draw(<s>, 1)"));
    let out = d.fail(&["build", "c/T/extra.typ"]);
    assert!(
        out.contains("<s> has 0 unused questions (2 are in final, 4 are in quiz); #draw(<s>, 1) asks for 1.\n    Write 1 more, or draw fewer."),
        "{out}"
    );
}

#[test]
fn past_terms_are_avoided_oldest_first_and_frozen() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 6)]), "W2025");
    d.ok(&["term", "c/W2026"]);
    d.ok(&["term", "c/W2027"]);

    let quiz = |date: &str| exam(&format!("date: \"{date}\", repeats: 0%"), "#draw(<s>, 2)");
    d.write("c/W2025/quiz.typ", &quiz("2025-02-01"));
    d.write("c/W2026/quiz.typ", &quiz("2026-02-01"));

    d.ok(&["build", "c/W2025/quiz.typ"]);
    let out = d.ok(&["build", "c/W2026/quiz.typ"]);
    assert!(
        out.contains(
            "✔ 0 expected repeats from the last 2 terms (avoided where possible: W2025/quiz)"
        ),
        "{out}"
    );

    let w25 = ids(&d.lock("c/W2025/sortes.lock"), "quiz");
    let w26 = ids(&d.lock("c/W2026/sortes.lock"), "quiz");
    assert!(w26.iter().all(|id| !w25.contains(id)));

    // Four from six: two must repeat, and they come from the oldest term.
    d.write(
        "c/W2027/quiz.typ",
        &exam("date: \"2026-03-01\", repeats: 0%", "#draw(<s>, 4)"),
    );

    let out = d.ok(&["build", "c/W2027/quiz.typ"]);
    assert!(
        out.contains("About 2 drawn questions are expected to repeat from the last 2 terms, more than the 0 that 0% of 4 questions allows. Write more questions, or set memory: 1 to count fewer past terms."),
        "{out}"
    );

    let w27 = ids(&d.lock("c/W2027/sortes.lock"), "quiz");
    assert!(
        w26.iter().all(|id| !w27.contains(id)),
        "{w27:?} repeats {w26:?}"
    );
    assert!(
        w25.iter().all(|id| w27.contains(id)),
        "{w27:?} should repeat {w25:?}"
    );

    // W2027's quiz is past its date, so W2026 is frozen now: its exam stays as
    // recorded, whatever the bank says, and can't be drawn again.
    let lock = d.read("c/W2026/sortes.lock");
    d.edit(
        "c/bank.typ",
        "#correct[s1 second option]",
        "s1 second option",
    );
    d.edit(
        "c/bank.typ",
        "- s1 third option",
        "- #correct[s1 third option]",
    );

    let frozen =
        "✔ quiz is in a frozen term (W2027 had an exam on 2026-03-01), so it stays as recorded.";
    let out = d.ok(&["build", "c/W2026/quiz.typ"]);
    assert!(out.contains(frozen), "{out}");

    let out = d.fail(&["build", "c/W2026/quiz.typ", "--redraw"]);
    assert!(
        out.contains(
            "✘ quiz is in a frozen term (W2027 had an exam on 2026-03-01), so it can't be drawn again."
        ),
        "{out}"
    );

    assert_eq!(d.read("c/W2026/sortes.lock"), lock);
}

#[test]
fn terms_beyond_memory_are_forgotten() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "W2025");
    d.ok(&["term", "c/W2026"]);
    d.ok(&["term", "c/W2027"]);
    let quiz = |date: &str, memory: &str| {
        exam(
            &format!("date: \"{date}\", repeats: 0%, memory: {memory}"),
            "#draw(<s>, 2)",
        )
    };
    d.write("c/W2025/quiz.typ", &quiz("2025-02-01", "2"));
    d.write("c/W2026/quiz.typ", &quiz("2026-02-01", "2"));
    d.ok(&["build", "c/W2025/quiz.typ"]);
    d.ok(&["build", "c/W2026/quiz.typ"]);
    let w25 = ids(&d.lock("c/W2025/sortes.lock"), "quiz");

    // Remembering only W2026, W2025's questions are fresh again.
    d.write("c/W2027/quiz.typ", &quiz("2999-02-01", "1"));
    let out = d.ok(&["build", "c/W2027/quiz.typ"]);
    assert!(
        out.contains(
            "✔ 0 expected repeats from the last term (avoided where possible: W2026/quiz)"
        ),
        "{out}"
    );
    let mut w27 = ids(&d.lock("c/W2027/sortes.lock"), "quiz");
    w27.sort();
    let mut w25 = w25;
    w25.sort();
    assert_eq!(w27, w25);

    // Remembering every term, all four questions are repeats.
    d.write("c/W2027/quiz.typ", &quiz("2999-02-01", "none"));
    let out = d.ok(&["build", "c/W2027/quiz.typ", "--redraw"]);
    assert!(
        out.contains("! About 2 drawn questions are expected to repeat from past terms, more than the 0 that 0% of 2 questions allows. Write more questions, or set memory: 1 to count fewer past terms."),
        "{out}"
    );

    d.write("c/W2027/quiz.typ", &quiz("2999-02-01", "-1"));
    let out = d.fail(&["build", "c/W2027/quiz.typ"]);
    assert!(
        out.contains(
            "✘ memory is how many past terms count, like memory: 2, or none for all of them"
        ),
        "{out}"
    );
}

#[test]
fn prints_shell_completions() {
    for (shell, mark) in [
        ("bash", "complete -F"),
        ("zsh", "#compdef sortes"),
        ("fish", "complete -c sortes"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_sortes"))
            .args(["completions", shell])
            .output()
            .unwrap();
        let script = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{shell}");
        assert!(script.contains(mark), "{shell}: {script}");
        assert!(script.contains("build"), "{shell}: {script}");
    }

    // Instructors don't need it, so the help doesn't list it.
    let help = Command::new(env!("CARGO_BIN_EXE_sortes"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&help.stdout).contains("completions"));
}

#[test]
fn renamed_id_is_stopped() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "T");
    d.write("c/T/quiz.typ", &exam("", "#pick(<s1>, <s2>)"));
    d.ok(&["build", "c/T/quiz.typ"]);

    d.edit("c/bank.typ", "#q(<s1>)", "#q(<s1-renamed>)");
    d.edit(
        "c/T/quiz.typ",
        "#pick(<s1>, <s2>)",
        "#pick(<s1-renamed>, <s2>)",
    );

    let out = d.fail(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains("✘ <s1-renamed> is <s1> under a new ID. IDs are permanent, because exams and past terms know questions by them.\n    Change it back to <s1>."),
        "{out}"
    );
}

#[test]
fn bank_mistakes_name_the_question_and_place() {
    need_typst!();
    let d = Dir::new();
    let good = bank(&[("s", 4)]);
    course(&d, &good, "T");
    d.write("c/T/quiz.typ", &exam("", "#draw(<s>, 2)"));

    d.write(
        "c/bank.typ",
        &good.replace("#correct[s2 third option]", "s2 third option"),
    );
    let out = d.fail(&["build", "c/T/quiz.typ"]);
    let line = line_of(&good, "#q(<s2>)");
    assert!(
        out.contains("✘ question <s2> has no choice marked #correct[...]"),
        "{out}"
    );
    assert!(out.contains(&format!("bank.typ:{line}:")), "{out}");
    assert!(!out.contains("lib.typ"), "{out}");

    d.write(
        "c/bank.typ",
        &good.replace(
            "  - s3 first option\n",
            "  - s3 first option\n  - extra one\n  - extra two\n",
        ),
    );
    let out = d.fail(&["build", "c/T/quiz.typ"]);
    let line = line_of(&good, "#q(<s3>)");
    assert!(
        out.contains("✘ question <s3> has 6 choices; Gradescope bubble sheets fit 2 to 5"),
        "{out}"
    );
    assert!(out.contains(&format!("bank.typ:{line}:")), "{out}");

    d.write("c/bank.typ", &good);
    d.write("c/T/quiz.typ", &exam("", "#draw(<s>, 5)"));
    let out = d.fail(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains("✘ <s> has 4 unused questions; #draw(<s>, 5) asks for 5.\n    Write 1 more, or draw fewer."),
        "{out}"
    );
}

#[test]
fn a_duplicate_id_stops_the_bank_and_the_build() {
    need_typst!();
    let d = Dir::new();
    let good = bank(&[("s", 4)]);
    course(&d, &good, "T");
    d.write("c/T/quiz.typ", &exam("", "#draw(<s>, 2)"));

    let r = d.typst_compile("c/bank.typ");
    assert!(r.ok, "{}", r.err);

    // A copied question that kept its ID.
    d.write("c/bank.typ", &good.replace("#q(<s3>)", "#q(<s2>)"));
    let r = d.typst_compile("c/bank.typ");
    assert!(!r.ok);
    assert!(
        r.err
            .contains("sortes: <s2> is the ID of two questions; give one of them a new ID"),
        "{}",
        r.err
    );

    let out = d.fail(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains("✘ <s2> is the ID of two questions; give one of them a new ID"),
        "{out}"
    );
}

#[test]
fn written_questions_take_one_line_or_a_box() {
    need_typst!();
    let d = Dir::new();
    let written = "
#q(<short>)[
  What is $2 + 2$?
  #blank(expect: [a *number*])[$4$]
  #why[Also accept four.]
]

#q(<long>, points: 4)[
  Explain addition.
  #answer(height: 6cm)[Counting on.]
]

#q(<open>)[
  Explain subtraction.
]

#q(<booklet>)[
  Derive subtraction.
  #answer(height: none)[Counting back.]
]

#q(<half>)[
  Prove subtraction.
  #answer(height: 50%)[By counting.]
]
";
    course(&d, &(bank(&[("s", 2)]) + written), "T");
    d.write(
        "c/T/quiz.typ",
        &exam(
            "",
            "#pick(<short>, <long>, <open>, <booklet>, <half>, <s1>)",
        ),
    );

    d.ok(&["build", "c/T/quiz.typ"]);
    let lock = d.lock("c/T/sortes.lock");
    assert_eq!(key(&lock, "quiz", "A")[..5], ["", "", "", "", ""]);
    assert!(d.path("c/T/PDFs/quiz.pdf").is_file());
    assert!(d.path("c/T/PDFs/quiz-sol.pdf").is_file());
}

/// How many stroked shapes an SVG page has.
fn strokes(svg: &str) -> usize {
    svg.matches("stroke=\"#").count()
}

#[test]
fn an_answer_with_height_none_prints_no_box() {
    need_typst!();
    let d = Dir::new();
    let one = |answer: &str| format!("{}#q(<x>)[\n  Explain.\n  {answer}\n]\n", import());
    d.write("box.typ", &one("#answer[Model.]"));
    d.write("none.typ", &one("#answer(height: none)[Model.]"));
    d.write("empty.typ", &one("#answer(height: none)[]"));

    assert_eq!(strokes(&d.typst_svg("box.typ", "print")), 1);
    assert_eq!(strokes(&d.typst_svg("box.typ", "sol")), 1);
    for f in ["none.typ", "empty.typ"] {
        assert_eq!(strokes(&d.typst_svg(f, "print")), 0, "{f}");
        assert_eq!(strokes(&d.typst_svg(f, "sol")), 0, "{f}");
    }
}

#[test]
fn an_answer_height_is_a_length_or_none() {
    need_typst!();
    let d = Dir::new();
    let good = bank(&[("s", 2)]);
    course(&d, &good, "T");
    d.write("c/T/quiz.typ", &exam("", "#pick(<s1>)"));

    for (height, shown) in [("\"none\"", "\"none\""), ("false", "false")] {
        let text = format!("{good}\n#q(<long>)[\n  Explain.\n  #answer(height: {height})[x]\n]\n");
        d.write("c/bank.typ", &text);
        let out = d.fail(&["build", "c/T/quiz.typ"]);
        assert!(
            out.contains(&format!(
                "✘ question <long> has #answer(height: {shown}); give height a length like 6cm, or none for no box"
            )),
            "{out}"
        );
        assert!(
            out.contains(&format!("bank.typ:{}:", line_of(&text, "#q(<long>)"))),
            "{out}"
        );
    }
}

#[test]
fn a_question_is_one_form() {
    need_typst!();
    let d = Dir::new();
    let good = bank(&[("s", 2)]);
    course(&d, &good, "T");
    d.write("c/T/quiz.typ", &exam("", "#pick(<s1>)"));

    for (extra, what) in [
        ("  #blank[x]\n", "choices and a #blank"),
        ("  #answer[x]\n", "choices and an #answer"),
    ] {
        d.write(
            "c/bank.typ",
            &good.replace(
                "  - s2 fourth option\n",
                &format!("  - s2 fourth option\n{extra}"),
            ),
        );
        let out = d.fail(&["build", "c/T/quiz.typ"]);
        assert!(
            out.contains(&format!(
                "✘ question <s2> has {what}; give it one of: choices, a #blank, or an #answer"
            )),
            "{out}"
        );
        assert!(
            out.contains(&format!("bank.typ:{}:", line_of(&good, "#q(<s2>)"))),
            "{out}"
        );
    }

    d.write(
        "c/bank.typ",
        &format!("{good}\n#q(<both>)[\n  Why?\n  #blank[x]\n  #answer[y]\n]\n"),
    );
    let out = d.fail(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains(
            "✘ question <both> has a #blank and an #answer; give it one of: choices, a #blank, or an #answer"
        ),
        "{out}"
    );
}

#[cfg(unix)]
#[test]
fn dates_are_local() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "T");
    // UTC+14 and UTC-12 are on different days at any moment.
    for (k, tz) in ["Etc/GMT-14", "Etc/GMT+12"].iter().enumerate() {
        let name = format!("quiz{k}");
        d.write(
            &format!("c/T/{name}.typ"),
            &exam(
                &format!("title: \"{name}\""),
                &format!("#pick(<s{}>)", k + 1),
            ),
        );

        let r = d.run_with("", &["build", &format!("c/T/{name}.typ")], &[("TZ", tz)]);
        assert!(r.ok, "{}", r.err);

        let date = Command::new("date")
            .arg("+%Y-%m-%d")
            .env("TZ", tz)
            .output()
            .unwrap();
        let date = String::from_utf8(date.stdout).unwrap();
        assert_eq!(
            d.lock("c/T/sortes.lock")["exams"][&name]["drawn"],
            date.trim()
        );
    }
}

#[test]
fn unreadable_lock_in_another_term_stops_the_build() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "W2027");
    d.write("c/W2026/sortes.lock", "{\"exams\": 3}");
    d.write("c/W2027/quiz.typ", &exam("", "#pick(<s1>)"));

    let out = d.fail(&["build", "c/W2027/quiz.typ"]);
    let bad = d.path("c/W2026/sortes.lock");
    assert!(
        out.contains(&format!(
            "✘ {} isn't a lock file this version of sortes can read",
            bad.display()
        )),
        "{out}"
    );
    assert!(!d.path("c/W2027/PDFs").exists());
}

#[test]
fn past_term_is_frozen_whatever_the_exam_file_says() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "W2026");
    d.ok(&["term", "c/W2027"]);

    d.write(
        "c/W2026/quiz.typ",
        &exam("date: \"2020-01-01\"", "#pick(<s1>, <s2>)"),
    );
    d.write("c/W2026/notes.typ", &exam("", "#draw(<s>, 2)"));
    d.ok(&["build", "c/W2026/quiz.typ"]);
    d.ok(&["build", "c/W2026/notes.typ"]);

    d.write(
        "c/W2027/quiz.typ",
        &exam("date: \"2021-01-01\"", "#draw(<s>, 2)"),
    );
    d.ok(&["build", "c/W2027/quiz.typ"]);

    let lock = d.read("c/W2026/sortes.lock");
    std::fs::remove_dir_all(d.path("c/W2026/PDFs")).unwrap();
    let frozen = |stem: &str| {
        format!("✔ {stem} is in a frozen term (W2027 had an exam on 2021-01-01), so it stays as recorded. Its PDFs are in c/W2026/PDFs.")
    };

    // A fix to the key: no regrade, nothing rendered.
    d.edit(
        "c/bank.typ",
        "#correct[s1 second option]",
        "s1 second option",
    );
    d.edit(
        "c/bank.typ",
        "- s1 third option",
        "- #correct[s1 third option]",
    );

    let out = d.ok(&["build", "c/W2026/quiz.typ"]);
    assert!(out.contains(&frozen("quiz")), "{out}");
    assert!(!out.contains("Answer key changed"), "{out}");

    // A date still to come: not upcoming again.
    d.write(
        "c/W2026/quiz.typ",
        &exam("date: \"2999-06-01\"", "#pick(<s1>, <s2>)"),
    );
    d.write(
        "c/W2026/notes.typ",
        &exam("date: \"2999-06-01\"", "#draw(<s>, 3)"),
    );

    for stem in ["quiz", "notes"] {
        let out = d.ok(&["build", &format!("c/W2026/{stem}.typ")]);
        assert!(out.contains(&frozen(stem)), "{out}");
    }

    // A file that no longer compiles.
    d.write(
        "c/W2026/quiz.typ",
        &exam("date: \"2020-01-01\"", "#pick(<s1>, <s2>)\n#nope"),
    );

    let out = d.ok(&["build", "c/W2026/quiz.typ"]);
    assert!(out.contains(&frozen("quiz")), "{out}");

    assert_eq!(d.read("c/W2026/sortes.lock"), lock);
    assert!(!d.path("c/W2026/PDFs").exists());
}

#[test]
fn drafting_the_next_term_keeps_this_one_open() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "W2027");
    d.ok(&["term", "c/F2027"]);

    // Next term's midterm is drafted and built before this term's midterm date.
    d.write(
        "c/W2027/midterm.typ",
        &exam("date: \"2999-02-26\"", "#draw(<s>, 2)"),
    );
    d.ok(&["build", "c/W2027/midterm.typ"]);
    d.write(
        "c/F2027/midterm.typ",
        &exam("date: \"2999-10-15\"", "#draw(<s>, 2)"),
    );
    d.ok(&["build", "c/F2027/midterm.typ"]);

    // This term stays open: bank fixes still reach it, and it can get new exams.
    d.edit(
        "c/bank.typ",
        "What is item 1 of s?",
        "Which is item 1 of s?",
    );
    let out = d.ok(&["build", "c/W2027/midterm.typ"]);
    assert!(out.contains("✔ Kept the draw in sortes.lock"), "{out}");

    // Only older terms are past, so F2027 doesn't count for repeats here.
    d.write(
        "c/W2027/final.typ",
        &exam("date: \"2999-04-20\"", "#draw(<s>, 2)"),
    );
    let out = d.ok(&["build", "c/W2027/final.typ"]);
    assert!(!out.contains("repeats"), "{out}");
}

#[test]
fn past_term_gets_no_new_exams() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "W2026");
    d.ok(&["term", "c/W2027"]);

    d.write(
        "c/W2026/quiz.typ",
        &exam("date: \"2020-01-01\"", "#draw(<s>, 2)"),
    );
    d.ok(&["build", "c/W2026/quiz.typ"]);

    d.write(
        "c/W2027/quiz.typ",
        &exam("date: \"2021-01-01\"", "#draw(<s>, 2)"),
    );
    d.ok(&["build", "c/W2027/quiz.typ"]);
    let lock = d.read("c/W2026/sortes.lock");

    d.write(
        "c/W2026/retake.typ",
        &exam("date: \"2999-06-01\"", "#draw(<s>, 2)"),
    );
    let out = d.fail(&["build", "c/W2026/retake.typ"]);
    assert!(
        out.contains(
            "✘ W2026 is frozen (W2027 had an exam on 2021-01-01), so it can't get new exams.\n    Make new exams in W2027."
        ),
        "{out}"
    );

    assert_eq!(d.read("c/W2026/sortes.lock"), lock);
    assert!(!d.path("c/W2026/PDFs/retake.pdf").exists());
}

#[test]
fn postponed_exam_is_upcoming_again() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "T");
    d.write(
        "c/T/quiz.typ",
        &exam("versions: 2, date: \"2020-01-01\"", "#draw(<s>, 3)"),
    );

    d.ok(&["build", "c/T/quiz.typ"]);
    let before = d.lock("c/T/sortes.lock");
    std::fs::remove_dir_all(d.path("c/T/PDFs")).unwrap();

    d.edit("c/T/quiz.typ", "2020-01-01", "2999-01-01");
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(
        out.contains("! quiz's date moved from 2020-01-01 to 2999-01-01; it's not given yet"),
        "{out}"
    );
    assert!(out.contains("✔ Kept the draw in sortes.lock"), "{out}");

    let after = d.lock("c/T/sortes.lock");
    assert_eq!(after["exams"]["quiz"]["date"], "2999-01-01");
    assert_eq!(
        after["exams"]["quiz"]["draws"],
        before["exams"]["quiz"]["draws"]
    );
    assert_eq!(
        after["exams"]["quiz"]["versions"],
        before["exams"]["quiz"]["versions"]
    );

    for f in ["quiz-A", "quiz-B", "quiz-A-sol", "quiz-B-sol"] {
        assert!(d.path(&format!("c/T/PDFs/{f}.pdf")).is_file(), "{f}.pdf");
    }

    // Upcoming now, so the next build says nothing about the date.
    let out = d.ok(&["build", "c/T/quiz.typ"]);
    assert!(!out.contains("date moved"), "{out}");
}

#[test]
fn failed_render_says_the_draw_is_saved() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "T");
    let body = "#draw(<s>, 2)\n#if \"sortes-version\" in sys.inputs { panic(\"broken template\") }";
    d.write("c/T/quiz.typ", &exam("", body));
    let out = d.fail(&["build", "c/T/quiz.typ"]);
    assert!(out.contains("broken template"), "{out}");
    assert!(
        out.contains("The draw is saved in sortes.lock; fix the file and build again."),
        "{out}"
    );
    assert_eq!(ids(&d.lock("c/T/sortes.lock"), "quiz").len(), 2);
}

#[test]
fn seed_needs_redraw_once_drawn() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 8)]), "T");
    d.write("c/T/quiz.typ", &exam("", "#draw(<s>, 3)"));

    let out = d.ok(&["build", "c/T/quiz.typ", "--seed", "7"]);
    assert!(out.contains("(seed 7)"), "{out}");

    let lock = d.read("c/T/sortes.lock");
    let out = d.fail(&["build", "c/T/quiz.typ", "--seed", "8"]);
    assert!(
        out.contains("✘ --seed only applies to a new draw; add --redraw to draw again with it."),
        "{out}"
    );
    assert_eq!(d.read("c/T/sortes.lock"), lock);
}

#[test]
fn date_must_be_a_day() {
    need_typst!();
    let d = Dir::new();
    course(&d, &bank(&[("s", 4)]), "T");
    for bad in [
        "2027/02/26",
        "27-02-2026",
        "2027-13-01",
        "2027-02-30",
        "2027-1-011",
    ] {
        d.write(
            "c/T/quiz.typ",
            &exam(&format!("date: \"{bad}\""), "#pick(<s1>)"),
        );
        let out = d.fail(&["build", "c/T/quiz.typ"]);
        assert!(
            out.contains("✘ date is the day of the exam, like date: \"2027-02-26\""),
            "{bad}: {out}"
        );
    }

    d.write("c/T/quiz.typ", &exam("date: \"2028-02-29\"", "#pick(<s1>)"));
    d.ok(&["build", "c/T/quiz.typ"]);
}
