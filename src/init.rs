//! `sortes init` creates a course: the bank and the project root.
//! `sortes term` creates a term inside a course: its lock, and an example exam
//! for the course's first term.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::lock::{self, Lock};
use crate::{typst, ui};

fn write_new(dir: &Path, name: &str, text: &str) -> Result<()> {
    let path = dir.join(name);
    if path.exists() {
        eprintln!(
            "  {} {name} {}",
            ui::dim("·"),
            ui::dim("already exists, left as is")
        );
    } else {
        std::fs::write(&path, text)?;
        ui::ok(name);
    }

    Ok(())
}

fn shown(p: &Path) -> String {
    p.strip_prefix(".").unwrap_or(p).display().to_string()
}

pub fn course(dir: PathBuf) -> Result<()> {
    std::fs::create_dir_all(&dir)?;
    if typst::install_package()? {
        ui::ok("Installed the @local/sortes Typst package");
    }

    write_new(&dir, "bank.typ", include_str!("../templates/bank.typ"))?;
    write_new(&dir, "typst.toml", include_str!("../templates/typst.toml"))?;

    eprintln!();
    eprintln!(
        "  Write questions in {}, then start a term:",
        shown(&dir.join("bank.typ"))
    );
    eprintln!("    sortes term {}", shown(&dir.join("W2027")));

    Ok(())
}

pub fn term(dir: PathBuf) -> Result<()> {
    let abs = std::path::absolute(&dir)?;
    let course = abs.parent().filter(|p| p.join("bank.typ").is_file());
    if course.is_none() {
        let name = abs.file_name().unwrap_or_default().to_string_lossy();
        bail!("there's no course here (no bank.typ next to {name}).\nCreate one with:  sortes init <folder>");
    }

    std::fs::create_dir_all(&dir)?;
    if typst::install_package()? {
        ui::ok("Installed the @local/sortes Typst package");
    }

    // An example exam only for a course's first term; later terms start empty.
    let first = std::fs::read_dir(course.unwrap())?
        .filter_map(|e| e.ok())
        .all(|e| e.path() == abs || !e.path().join(lock::FILE).exists());
    if first {
        write_new(
            &dir,
            "midterm.typ",
            include_str!("../templates/midterm.typ"),
        )?;
    }

    let lock_path = dir.join(lock::FILE);
    if !lock_path.exists() {
        Lock::empty().write(&lock_path)?;
        ui::ok(lock::FILE);
    }

    eprintln!();
    eprintln!("  Write this term's exams in {}/, then:", shown(&dir));
    eprintln!(
        "    sortes build {}",
        shown(&dir.join(if first { "midterm.typ" } else { "<exam>.typ" }))
    );
    Ok(())
}
