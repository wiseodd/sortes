//! Talking to the `typst` binary.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde_json::Value;

/// The project root to hand Typst: the nearest directory with a `typst.toml`
/// (a course made by `sortes init`) or a `.git`, so exams can include
/// `../bank.typ`; else the exam's own directory.
pub fn root_for(exam: &Path) -> PathBuf {
    let dir = exam.parent().map(Path::to_path_buf).unwrap_or_default();
    dir.ancestors()
        .find(|d| d.join("typst.toml").is_file() || d.join(".git").exists())
        .map(Path::to_path_buf)
        .unwrap_or(dir)
}

fn typst() -> Command {
    Command::new(std::env::var_os("SORTES_TYPST").unwrap_or_else(|| "typst".into()))
}

fn spawn_error(e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        anyhow::anyhow!("sortes needs Typst, and `typst` isn't on your PATH.\nInstall it from https://github.com/typst/typst#installation")
    } else {
        e.into()
    }
}

/// All `<sortes>` metadata in the exam, in document order.
pub fn query(exam: &Path, root: &Path, name: &str) -> Result<Vec<Value>> {
    let run = |args: &[&str]| {
        typst()
            .args(args)
            .arg("--root")
            .arg(root)
            .args(["--input", "sortes-mode=print"])
            .args(["--input", &format!("sortes-exam={name}")])
            .output()
            .map_err(spawn_error)
    };

    let file = exam.to_str().context("exam path isn't valid UTF-8")?;
    // `typst eval` replaces `typst query` from Typst 0.15 on.
    let mut out = run(&["eval", "query(<sortes>).map(it => it.value)", "--in", file])?;
    if !out.status.success()
        && String::from_utf8_lossy(&out.stderr).contains("unrecognized subcommand")
    {
        out = run(&["query", file, "<sortes>", "--field", "value"])?;
    }

    if !out.status.success() {
        bail!("{}", explain(exam, &out.stderr));
    }
    serde_json::from_slice(&out.stdout).context("couldn't read what Typst reported about the exam")
}

pub fn compile(
    exam: &Path,
    root: &Path,
    out: &Path,
    name: &str,
    version: &str,
    mode: &str,
) -> Result<()> {
    let output = typst()
        .arg("compile")
        .arg(exam)
        .arg(out)
        .arg("--root")
        .arg(root)
        .args(["--input", &format!("sortes-exam={name}")])
        .args(["--input", &format!("sortes-version={version}")])
        .args(["--input", &format!("sortes-mode={mode}")])
        .args(["--input", &format!("mode={mode}")])
        .output()
        .map_err(spawn_error)?;

    if !output.status.success() {
        bail!("{}", explain(exam, &output.stderr));
    }
    Ok(())
}

/// Turn Typst's error output into a message. Errors raised by the sortes
/// package are already written for people, so keep only the message and where
/// in your files it happened, not the package's source.
fn explain(exam: &Path, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let raw = || {
        format!(
            "Typst couldn't compile {}:\n{}",
            exam.display(),
            text.trim_end()
        )
    };

    let Some(msg) = text
        .lines()
        .find(|l| l.starts_with("error:"))
        .and_then(|l| l.split_once("sortes: "))
        .map(|(_, m)| m.to_string())
    else {
        return raw();
    };

    // The innermost place in your own files: "while calling `q` at bank.typ:6:1"
    // (Typst 0.15) or a "┌─ bank.typ:6:1" excerpt (Typst 0.14).
    let place = text.lines().find_map(|l| {
        let l = l.trim();
        let p = if l.starts_with("while ") {
            l.rsplit_once(" at ").map(|(_, p)| p)
        } else {
            l.strip_prefix("┌─ ")
        }?;
        // Frames in packages (`@preview/sortes:...`) aren't yours to fix.
        (!p.starts_with('@')).then(|| p.to_string())
    });

    match place {
        Some(p) => format!("{msg}\nat {p}"),
        None => msg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V015: &str =
        "error: assertion failed: sortes: question <logit> has no choice marked #correct[...]
    ┌─ @preview/sortes:0.1.0/lib.typ:191:4
    │
191 │     assert(right.len() > 0, message: \"sortes: ...\")
    │     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

  while calling `q` at c/bank.typ:90:1
    q(<logit>)[…]
  while including `../bank.typ` at c/W2027/midterm.typ:4:8
    include \"../bank.typ\"
";

    const V014: &str =
        "error: assertion failed: sortes: question <logit> has no choice marked #correct[...]
    ┌─ @preview/sortes:0.1.0/lib.typ:191:4
    │
191 │     assert(right.len() > 0, message: \"sortes: ...\")
    │     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

help: error occurred in this call of function `q`
    ┌─ c/bank.typ:90:1
    │
 90 │ #q(<logit>)[
    │  ^^^^^^^^^^
";

    #[test]
    fn package_errors_keep_the_message_and_place() {
        let want = "question <logit> has no choice marked #correct[...]\nat c/bank.typ:90:1";
        assert_eq!(explain(Path::new("midterm.typ"), V015.as_bytes()), want);
        assert_eq!(explain(Path::new("midterm.typ"), V014.as_bytes()), want);
    }

    #[test]
    fn other_errors_are_passed_on() {
        let raw = "error: unknown variable: drw\n  ┌─ midterm.typ:3:2\n";
        assert_eq!(
            explain(Path::new("midterm.typ"), raw.as_bytes()),
            format!("Typst couldn't compile midterm.typ:\n{}", raw.trim_end())
        );
    }

    #[test]
    fn root_is_the_course() {
        let base = std::env::temp_dir().join(format!("sortes-unit-{}-root", std::process::id()));
        let term = base.join("course").join("W2027");
        std::fs::create_dir_all(&term).unwrap();
        assert_eq!(root_for(&term.join("midterm.typ")), term);
        std::fs::write(base.join("course").join("typst.toml"), "").unwrap();
        assert_eq!(root_for(&term.join("midterm.typ")), base.join("course"));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
