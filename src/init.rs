//! `sortes init` creates a course: the bank and the project root.
//! `sortes term` creates a term inside a course: its directory and lock.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use crate::lock::{self, Lock};
use crate::ui;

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
        bail!("there's no course here (no bank.typ next to {name}).\nCreate one with:  sortes init <directory>");
    }

    std::fs::create_dir_all(&dir)?;

    let lock_path = dir.join(lock::FILE);
    if !lock_path.exists() {
        Lock::empty().write(&lock_path)?;
        ui::ok(lock::FILE);
    }

    eprintln!();
    eprintln!("  Write this term's exams in {}/, then:", shown(&dir));
    eprintln!("    sortes build {}", shown(&dir.join("<exam>.typ")));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn templates_import_the_typst_package_version() {
        let manifest = include_str!("../typst/typst.toml");
        let version = manifest
            .lines()
            .find_map(|l| l.strip_prefix("version = \""))
            .and_then(|v| v.strip_suffix('"'))
            .unwrap();

        let import = format!("#import \"@preview/sortes:{version}\": *");
        assert!(include_str!("../templates/bank.typ").starts_with(&import));
        assert!(include_str!("../tests/midterm.typ").starts_with(&import));
    }
}
