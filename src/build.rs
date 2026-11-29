//! `sortes build`: draw if needed, write the lock, render the PDFs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

use crate::draw::{self, fmt_points, plural, Edits, Exam, Outcome, Past, Shape};
use crate::lock::{self, Entry, Key, Lock};
use crate::{typst, ui};

pub fn run(exam_path: &Path, redraw: bool, seed: Option<u64>) -> Result<()> {
    let files = Files::of(exam_path)?;
    typst::install_package()?;

    // The exam reads the lock, so it has to exist before Typst runs.
    let mut lock = match Lock::read(&files.lock)? {
        Some(l) => l,
        None => {
            let l = Lock::empty();
            l.write(&files.lock)?;
            l
        }
    };

    let siblings = sibling_locks(&files.dir)?;
    let mut recorded = lock.exams.get(&files.stem).cloned();

    // Once an exam of a later term is past its date, this term is frozen: nothing in it changes.
    if let Some(later) = started(&lock).and_then(|ours| newer_term(&ours, &siblings)) {
        return frozen_term(&files, recorded.is_some(), &later, redraw);
    }

    if seed.is_some() && !redraw && recorded.is_some() {
        bail!("--seed only applies to a new draw; add --redraw to draw again with it.");
    }

    let exam = typst::query(&files.exam, &files.root, &files.stem).and_then(Exam::from_metadata)?;
    if let Some(entry) = recorded.as_mut() {
        postpone(entry, &exam, &files.stem);
    }

    // A term without exams yet starts on this exam's date, or today if it has none.
    let ours = started(&lock)
        .or_else(|| exam.date.clone())
        .unwrap_or_else(lock::today);
    if let Some(later) = newer_term(&ours, &siblings) {
        return frozen_term(&files, false, &later, redraw);
    }

    // A given exam is a record of what students wrote on: nothing in it changes.
    if let Some(entry) = recorded.as_ref().filter(|e| e.given()) {
        let stem = &files.stem;
        let when = entry.date.clone().unwrap_or_default();

        if redraw {
            bail!(
                "{stem} was given on {when}, so it can't be drawn again.\nTo make a new exam from it, copy {stem}.typ to a new name."
            );
        }

        ui::ok(&format!(
            "{stem} was given on {when}, so it stays as recorded. Its PDFs are in {}.",
            show(&files.pdfs)
        ));
        return Ok(());
    }

    check_ids(&exam, all_locks(&lock, &siblings))?;

    let old = if redraw { None } else { recorded };
    let seed = seed
        .or(old.as_ref().and_then(|e| e.seed))
        .or(exam.seed)
        .unwrap_or_else(draw::new_seed);

    let entry = draw_exam(&files, &exam, old.as_ref(), &lock, &siblings, &ours, seed)?;

    lock.exams.insert(files.stem.clone(), entry);
    lock.write(&files.lock)?;

    render(&files, &exam, &["print", "sol"]).map_err(|e| {
        anyhow!(
            "{e:#}\nThe draw is saved in {}; fix the file and build again.",
            lock::FILE
        )
    })?;

    eprintln!("    {}", show(&files.lock));
    eprintln!("    {}", list(&files, &exam, "print"));
    eprintln!("    {}", list(&files, &exam, "sol"));

    Ok(())
}

/// Where an exam's files are.
struct Files {
    exam: PathBuf,
    dir: PathBuf,
    stem: String,
    lock: PathBuf,
    /// The Typst project root.
    root: PathBuf,
    pdfs: PathBuf,
}

impl Files {
    fn of(exam: &Path) -> Result<Files> {
        if !exam.is_file() {
            bail!("there's no file {}", exam.display());
        }

        let dir = exam
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));

        let stem = exam
            .file_stem()
            .context("the exam needs a file name")?
            .to_string_lossy()
            .to_string();

        Ok(Files {
            exam: exam.to_path_buf(),
            dir: dir.to_path_buf(),
            stem,
            lock: dir.join(lock::FILE),
            root: typst::root_for(&std::path::absolute(exam)?),
            pdfs: dir.join("PDFs"),
        })
    }

    fn pdf(&self, exam: &Exam, version: &str, mode: &str) -> PathBuf {
        pdf(&self.pdfs, &self.stem, exam.versions, version, mode)
    }
}

/// A path as the instructor would type it, without a leading `./`.
fn show(p: &Path) -> String {
    p.strip_prefix(".").unwrap_or(p).display().to_string()
}

fn pdf(dir: &Path, stem: &str, versions: usize, version: &str, mode: &str) -> PathBuf {
    let mut s = stem.to_string();

    if versions > 1 {
        s = format!("{s}-{version}");
    }

    if mode == "sol" {
        s.push_str("-sol");
    }

    dir.join(format!("{s}.pdf"))
}

/// One mode's PDFs for the summary: all of them, or the first and last of many.
fn list(f: &Files, exam: &Exam, mode: &str) -> String {
    let files: Vec<PathBuf> = exam
        .version_names()
        .iter()
        .map(|v| f.pdf(exam, v, mode))
        .collect();

    // The directory once, then just the file names.
    let name = |p: &Path| p.file_name().unwrap().to_string_lossy().to_string();
    match files.as_slice() {
        [one] => show(one),
        [first, second] => format!("{}, {}", show(first), name(second)),
        [first, .., last] => format!("{} … {}", show(first), name(last)),
        [] => String::new(),
    }
}

/// Render every version in each of `modes`, in parallel.
fn render(f: &Files, exam: &Exam, modes: &[&str]) -> Result<()> {
    std::fs::create_dir_all(&f.pdfs)?;

    let jobs: Vec<(String, &str, PathBuf)> = exam
        .version_names()
        .into_iter()
        .flat_map(|v| {
            modes
                .iter()
                .map(move |&m| (v.clone(), m, f.pdf(exam, &v, m)))
        })
        .collect();

    std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(v, m, out)| s.spawn(|| typst::compile(&f.exam, &f.root, out, &f.stem, v, m)))
            .collect();

        handles
            .into_iter()
            .map(|h| h.join().expect("render thread panicked"))
            .collect::<Result<Vec<_>>>()
    })?;

    Ok(())
}

/// An exam in a frozen term: it stays as recorded, can't be drawn again, and
/// the term gets no new exams. `later` is the later term and the date of its
/// exam that froze this one.
fn frozen_term(f: &Files, recorded: bool, later: &(String, String), redraw: bool) -> Result<()> {
    let (term, date) = later;
    let why = format!("{term} had an exam on {date}");

    if !recorded {
        let ours = std::path::absolute(&f.dir)?
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        bail!("{ours} is frozen ({why}), so it can't get new exams.\nMake new exams in {term}.");
    }

    if redraw {
        bail!(
            "{} is in a frozen term ({why}), so it can't be drawn again.",
            f.stem
        );
    }

    ui::ok(&format!(
        "{} is in a frozen term ({why}), so it stays as recorded. Its PDFs are in {}.",
        f.stem,
        show(&f.pdfs)
    ));

    Ok(())
}

/// A given exam whose date moved to today or later isn't given after all.
fn postpone(entry: &mut Entry, exam: &Exam, stem: &str) {
    let upcoming = exam.date.as_ref().is_some_and(|d| *d >= lock::today());

    if !entry.given() || !upcoming {
        return;
    }

    ui::note(&format!(
        "{stem}'s date moved from {} to {}; it's not given yet",
        entry.date.clone().unwrap_or_default(),
        exam.date.clone().unwrap_or_default()
    ));

    entry.date = exam.date.clone();
}

/// Draw the exam, keeping what `old` drew where it still fits, report what
/// happened, and return the lock entry.
fn draw_exam(
    f: &Files,
    exam: &Exam,
    old: Option<&Entry>,
    lock: &Lock,
    siblings: &[(String, Lock)],
    ours: &str,
    seed: u64,
) -> Result<Entry> {
    let term = used_this_term(lock, &f.stem);
    let past = past_exams(siblings, exam.memory, ours);
    let outcome = draw::draw(exam, old, &term, &past, seed)?;

    for id in outcome.draws.iter().flatten() {
        if let Some(other) = term.get(id) {
            ui::note(&format!("<{id}> is also in {other}"));
        }
    }

    let draws = outcome.draws.clone();
    let (points, uneven) = draw::points(exam, &draws, old)?;
    let (versions, edits) = draw::versions(exam, &draws, seed, old);
    let shapes = draws
        .iter()
        .flatten()
        .map(|id| (id.clone(), Shape::of(&exam.bank[id])))
        .collect();

    let mut entry = Entry {
        date: exam.date.clone(),
        drawn: old
            .and_then(|e| e.drawn.clone())
            .or_else(|| Some(lock::today())),
        title: exam.title.clone(),
        seed: Some(seed),
        requests: exam.raw_requests.clone(),
        draws,
        points,
        versions,
        shapes,
        key: BTreeMap::new(),
    };

    entry.key = entry.letters();

    let past_terms = past
        .iter()
        .filter_map(|p| p.label.split_once('/').map(|(term, _)| term))
        .collect::<HashSet<_>>()
        .len();
    report_draw(f, exam, &entry, old, &outcome, past_terms, seed)?;
    report_edits(&edits);

    if let Some(old) = old {
        for m in key_changes(
            &f.stem,
            exam.versions,
            &recorded_key(old),
            &entry.key,
            &f.pdfs,
        ) {
            ui::note(&m);
        }

        for m in points_changes(&old.points_in_order(), &entry.points_in_order()) {
            ui::note(&m);
        }
    }

    if let Some(note) = uneven.filter(|_| !outcome.fresh.is_empty()) {
        ui::note(&note);
    }

    Ok(entry)
}

/// The summary line, what was drawn and what it replaced, and the expected
/// repeats from the `past_terms` past terms that count.
fn report_draw(
    f: &Files,
    exam: &Exam,
    entry: &Entry,
    old: Option<&Entry>,
    outcome: &Outcome,
    past_terms: usize,
    seed: u64,
) -> Result<()> {
    let n = entry.ids().count();
    let total: f64 = entry.points.values().sum();
    let title = exam.title.clone().unwrap_or_else(|| f.stem.clone());
    let mut line = format!("{} · {n} {}", ui::bold(&title), plural(n, "question"));

    if exam.versions > 1 {
        write!(line, " · {} versions", exam.versions)?;
    }

    if total > 0.0 {
        write!(line, " · {} points", fmt_points(total))?;
    }

    eprintln!("  {line}");

    let draws = exam
        .requests
        .iter()
        .filter(|r| matches!(r, draw::Request::Draw { .. }))
        .count();

    if outcome.fresh.is_empty() {
        if draws > 0 {
            ui::ok(&format!("Kept the draw in {}", lock::FILE));
        }
        return Ok(());
    }

    let kept = match draws - outcome.fresh.len() {
        0 => String::new(),
        1 => "; the other draw is unchanged".to_string(),
        k => format!("; the other {k} draws are unchanged"),
    };

    ui::ok(&format!(
        "Drew {}{kept} {}",
        outcome.fresh.join(", "),
        ui::dim(&format!("(seed {seed})"))
    ));

    if let Some(old) = old {
        let ids = |e: &Entry, other: &Entry| -> Vec<String> {
            let others: HashSet<&String> = other.ids().collect();
            e.ids()
                .filter(|id| !others.contains(id))
                .map(|id| format!("<{id}>"))
                .collect()
        };
        let (gone, added) = (ids(old, entry), ids(entry, old));
        if !gone.is_empty() && !added.is_empty() {
            ui::ok(&format!(
                "Replaced {} with {}",
                gone.join(", "),
                added.join(", ")
            ));
        }
    }

    let Some(expected) = outcome.expected else {
        return Ok(());
    };

    let avoided = if outcome.avoided.is_empty() {
        String::new()
    } else {
        format!(
            " {}",
            ui::dim(&format!(
                "(avoided where possible: {})",
                outcome.avoided.join(", ")
            ))
        )
    };

    let terms = match exam.memory {
        None => "past terms".to_string(),
        Some(1) => "the last term".to_string(),
        Some(m) => format!("the last {m} terms"),
    };

    if outcome.over {
        let (about, cap) = expected_and_cap(expected, exam.repeats * n as f64);
        let drawn = if about == "1" {
            "drawn question is"
        } else {
            "drawn questions are"
        };
        ui::note(&format!(
            "About {about} {drawn} expected to repeat from {terms}, more than the {cap} that {}% of {n} {} allows. Write more questions, or set memory: {} to count fewer past terms.{avoided}",
            fmt_points(exam.repeats * 100.0),
            plural(n, "question"),
            past_terms.saturating_sub(1)
        ));
    } else {
        // One decimal, without a trailing ".0".
        ui::ok(&format!(
            "{} expected repeats from {terms}{avoided}",
            fmt_points((expected * 10.0).round() / 10.0)
        ));
    }

    Ok(())
}

/// Which questions were edited since the last build, and how their choices moved.
fn report_edits(edits: &Edits) {
    let ids = |moved: bool| -> String {
        let ids = edits
            .changed
            .iter()
            .filter(|id| edits.moved.contains(id) == moved);
        ids.map(|id| format!("<{id}>"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    if edits.changed.len() > edits.moved.len() {
        ui::note(&format!(
            "Edited since the last build, kept the printed choice order: {}",
            ids(false)
        ));
    }
    if !edits.moved.is_empty() {
        ui::note(&format!(
            "Edited since the last build, rewritten choices moved to the end: {}",
            ids(true)
        ));
    }
}

/// This directory's lock and its siblings', for the ID rename guard.
fn all_locks<'a>(lock: &'a Lock, siblings: &'a [(String, Lock)]) -> impl Iterator<Item = &'a Lock> {
    std::iter::once(lock).chain(siblings.iter().map(|(_, l)| l))
}

/// The key as last reported, or as the choice orders give it for older locks.
fn recorded_key(e: &Entry) -> Key {
    if e.key.is_empty() {
        e.letters()
    } else {
        e.key.clone()
    }
}

/// The expected repeats and their cap as text, with as many decimals (one to
/// three) as it takes for them not to read the same.
fn expected_and_cap(expected: f64, cap: f64) -> (String, String) {
    let at = |x: f64, digits: i32| {
        let scale = 10f64.powi(digits);
        fmt_points((x * scale).round() / scale)
    };

    let mut digits = 1;
    while digits < 3 && at(expected, digits) == at(cap, digits) {
        digits += 1;
    }
    (at(expected, digits), at(cap, digits))
}

/// Which question numbers' answers changed, one message per version.
fn key_changes(stem: &str, versions: usize, old: &Key, new: &Key, pdfs: &Path) -> Vec<String> {
    let mut out = Vec::new();
    // A question without a letter (one line or a box) shows as "–".
    let show = |s: &String| {
        if s.is_empty() {
            "–".to_string()
        } else {
            s.clone()
        }
    };

    for (version, b) in new {
        let Some(a) = old.get(version) else { continue };
        let diffs: Vec<(usize, String)> = (0..a.len().min(b.len()))
            .filter(|&k| a[k] != b[k])
            .map(|k| (k + 1, format!("{}→{}", show(&a[k]), show(&b[k]))))
            .collect();

        let mut tail = String::new();
        let span = |from: usize, to: usize| {
            if from == to {
                format!("{from} is")
            } else {
                format!("{from}–{to} are")
            }
        };
        if b.len() > a.len() {
            tail = format!("; {} new", span(a.len() + 1, b.len()));
        } else if a.len() > b.len() {
            tail = format!("; {} gone", span(b.len() + 1, a.len()));
        }

        if diffs.is_empty() && tail.is_empty() {
            continue;
        }

        let sol = pdf(pdfs, stem, versions, version, "sol");
        let sol = sol.file_name().unwrap().to_string_lossy().to_string();
        let what = match diffs.as_slice() {
            [] => String::new(),
            d if d.len() <= 4 => d
                .iter()
                .map(|(k, x)| format!("{k} {x}"))
                .collect::<Vec<_>>()
                .join(", "),
            d => format!("questions {}–{} (see {sol})", d[0].0, d[d.len() - 1].0),
        };
        let what = if what.is_empty() {
            tail.trim_start_matches("; ").to_string()
        } else {
            what + &tail
        };
        out.push(format!("Answer key changed in version {version}: {what}"));
    }

    out
}

/// Which question numbers' points changed, one message per version.
fn points_changes(
    old: &BTreeMap<String, Vec<Option<f64>>>,
    new: &BTreeMap<String, Vec<Option<f64>>>,
) -> Vec<String> {
    let mut out = Vec::new();
    for (version, b) in new {
        let Some(a) = old.get(version) else { continue };
        let diffs: Vec<String> = (0..a.len().min(b.len()))
            .filter(|&k| a[k] != b[k])
            .map(|k| {
                let f = |p: Option<f64>| p.map(fmt_points).unwrap_or_else(|| "–".into());
                format!("{} {}→{}", k + 1, f(a[k]), f(b[k]))
            })
            .collect();

        if diffs.is_empty() {
            continue;
        }

        let first = diffs[0].split(' ').next().unwrap_or_default().to_string();
        let last = diffs[diffs.len() - 1]
            .split(' ')
            .next()
            .unwrap_or_default()
            .to_string();
        let what = if diffs.len() <= 4 {
            diffs.join(", ")
        } else {
            format!("questions {first}–{last}")
        };
        out.push(format!("Points changed in version {version}: {what}"));
    }

    out
}

/// Lock files of the sibling directories (other terms), with the directory names.
fn sibling_locks(dir: &Path) -> Result<Vec<(String, Lock)>> {
    let dir = std::path::absolute(dir)?;
    let Some(parent) = dir.parent() else {
        return Ok(vec![]);
    };

    let mut out = Vec::new();
    for entry in std::fs::read_dir(parent)? {
        let path = entry?.path();
        if !path.is_dir() || path == dir {
            continue;
        }
        if let Some(lock) = Lock::read(&path.join(lock::FILE))? {
            out.push((
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
                lock,
            ));
        }
    }
    Ok(out)
}

/// When a term starts: the earliest date of its exams, where an exam without
/// `date:` counts the day it was first drawn.
fn started(lock: &Lock) -> Option<String> {
    lock.exams.values().filter_map(|e| e.when().cloned()).min()
}

/// The first sibling term that starts after `ours` and has an exam past its
/// date, with that exam's date: it freezes the term that started on `ours`.
/// A later term whose exams are all still to come freezes nothing.
fn newer_term(ours: &str, siblings: &[(String, Lock)]) -> Option<(String, String)> {
    siblings.iter().find_map(|(name, l)| {
        let later = started(l).is_some_and(|d| d.as_str() > ours);
        let past = l
            .exams
            .values()
            .filter(|e| e.given())
            .filter_map(|e| e.date.clone())
            .min()?;
        later.then(|| (name.clone(), past))
    })
}

/// Question IDs used by the other exams in this directory's lock, mapped to the
/// exam's name.
fn used_this_term(lock: &Lock, own: &str) -> HashMap<String, String> {
    let mut used = HashMap::new();
    for (name, entry) in &lock.exams {
        if name != own {
            for id in entry.ids() {
                used.entry(id.clone()).or_insert_with(|| name.clone());
            }
        }
    }
    used
}

/// The exams of the past terms of the term that started on `ours`, i.e. the
/// terms that start before it, newest first. Only the `memory` most recent
/// past terms count, or all of them if `memory` is none.
fn past_exams(siblings: &[(String, Lock)], memory: Option<usize>, ours: &str) -> Vec<Past> {
    // The remembered terms: the most recent first.
    let mut terms: Vec<&(String, Lock)> = siblings
        .iter()
        .filter(|(_, lock)| started(lock).is_some_and(|d| d.as_str() < ours))
        .collect();
    terms.sort_by_key(|(_, lock)| std::cmp::Reverse(started(lock)));
    terms.truncate(memory.unwrap_or(terms.len()));

    let mut found: Vec<(Option<String>, Past)> = Vec::new();
    for (directory, lock) in terms {
        for (name, e) in &lock.exams {
            let ids = e.ids().cloned().collect();
            found.push((
                e.when().cloned(),
                Past {
                    label: format!("{directory}/{name}"),
                    ids,
                },
            ));
        }
    }

    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Question IDs are permanent: exams and past terms know questions only by
/// them. Stop if a question that exams used now has a new ID but exactly the
/// same text, which is a rename by accident.
fn check_ids<'a>(exam: &Exam, locks: impl Iterator<Item = &'a Lock>) -> Result<()> {
    let body = |s: &Shape| {
        let mut t = s.texts.clone();
        t.sort();
        (s.stem.clone(), t)
    };

    let mut recorded: HashSet<String> = HashSet::new();
    let mut gone: BTreeMap<String, Shape> = BTreeMap::new();
    for lock in locks {
        for e in lock.exams.values() {
            for id in e.ids() {
                recorded.insert(id.clone());
                if !exam.bank.contains_key(id) {
                    if let Some(s) = e.shapes.get(id).filter(|s| s.stem.is_some()) {
                        gone.entry(id.clone()).or_insert_with(|| s.clone());
                    }
                }
            }
        }
    }

    for q in exam.bank.values().filter(|q| !recorded.contains(&q.id)) {
        let now = body(&Shape::of(q));
        if let Some((old, _)) = gone.iter().find(|(_, s)| body(s) == now) {
            bail!(
                "<{}> is <{old}> under a new ID. IDs are permanent, because exams and past terms know questions by them.\nChange it back to <{old}>.",
                q.id
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{build, draw_req, exam, section};

    fn key(pairs: &[(&str, &[&str])]) -> Key {
        pairs
            .iter()
            .map(|(v, l)| (v.to_string(), l.iter().map(|s| s.to_string()).collect()))
            .collect()
    }

    #[test]
    fn key_changes_name_the_questions() {
        let pdfs = Path::new("PDFs");
        let old = key(&[("A", &["A", "B", "C", "", "D"]), ("B", &["A", "B"])]);

        let new = key(&[("A", &["A", "C", "C", "B", "D"]), ("B", &["A", "B"])]);
        assert_eq!(
            key_changes("midterm", 2, &old, &new, pdfs),
            ["Answer key changed in version A: 2 B→C, 4 –→B"]
        );

        let new = key(&[("A", &["A", "B", "C", "", "D", "A", "B"]), ("B", &["A"])]);
        assert_eq!(
            key_changes("midterm", 2, &old, &new, pdfs),
            [
                "Answer key changed in version A: 6–7 are new",
                "Answer key changed in version B: 2 is gone"
            ]
        );

        let new = key(&[("A", &["B", "C", "D", "A", "A"])]);
        assert_eq!(
            key_changes("midterm", 1, &old, &new, pdfs),
            ["Answer key changed in version A: questions 1–5 (see midterm-sol.pdf)"]
        );

        let new = key(&[("A", &["B", "C", "D", "A", "A"]), ("B", &["A", "B"])]);
        assert_eq!(
            key_changes("midterm", 2, &old, &new, pdfs),
            ["Answer key changed in version A: questions 1–5 (see midterm-A-sol.pdf)"]
        );

        assert!(key_changes("midterm", 2, &old, &old, pdfs).is_empty());
    }

    #[test]
    fn expected_repeats_and_cap_never_read_the_same() {
        // One decimal when that tells them apart.
        assert_eq!(expected_and_cap(2.0, 0.4), ("2".into(), "0.4".into()));
        assert_eq!(expected_and_cap(0.5, 0.0), ("0.5".into(), "0".into()));
        // More decimals when one decimal would make them look equal.
        assert_eq!(
            expected_and_cap(3.0 / 7.0, 0.4),
            ("0.43".into(), "0.4".into())
        );
        assert_eq!(expected_and_cap(1.0, 0.99), ("1".into(), "0.99".into()));
        assert_eq!(expected_and_cap(1.0, 0.999), ("1".into(), "0.999".into()));
    }

    #[test]
    fn points_changes_name_the_questions() {
        let old = BTreeMap::from([("A".to_string(), vec![Some(2.0), Some(2.5), None, Some(1.0)])]);

        let new = BTreeMap::from([(
            "A".to_string(),
            vec![Some(2.0), Some(2.0), Some(1.0), Some(1.0)],
        )]);
        assert_eq!(
            points_changes(&old, &new),
            ["Points changed in version A: 2 2.5→2, 3 –→1"]
        );

        let new = BTreeMap::from([("A".to_string(), vec![Some(9.0); 3])]);
        assert_eq!(
            points_changes(&old, &new),
            ["Points changed in version A: 1 2→9, 2 2.5→9, 3 –→9"]
        );

        let many = BTreeMap::from([("A".to_string(), vec![Some(1.0); 6])]);
        let new = BTreeMap::from([("A".to_string(), vec![Some(2.0); 6])]);
        assert_eq!(
            points_changes(&many, &new),
            ["Points changed in version A: questions 1–6"]
        );

        assert!(points_changes(&old, &old).is_empty());
    }

    fn lock_with(entry: Entry) -> Lock {
        let mut lock = Lock::empty();
        lock.exams.insert("midterm".into(), entry);
        lock
    }

    #[test]
    fn renamed_question_with_the_same_text_is_stopped() {
        let e = exam(section("a", "a", 3), vec![draw_req("a", 3)], 1, None);
        let lock = lock_with(build(&e, None, 1));

        // Same bank: fine.
        check_ids(&e, std::iter::once(&lock)).unwrap();

        // a2 renamed to a2-new, word for word.
        let mut renamed = e.bank["a2"].clone();
        renamed.id = "a2-new".into();
        let mut e2 = exam(
            e.bank.values().cloned().collect(),
            e.raw_requests.clone(),
            1,
            None,
        );
        e2.bank.remove("a2");
        e2.bank.insert("a2-new".into(), renamed.clone());

        let msg = check_ids(&e2, std::iter::once(&lock))
            .unwrap_err()
            .to_string();
        assert_eq!(
            msg,
            "<a2-new> is <a2> under a new ID. IDs are permanent, because exams and past terms know questions by them.\n\
             Change it back to <a2>."
        );

        // A real rewrite under a new ID is a new question.
        renamed.stem = "[Something else]".into();
        e2.bank.insert("a2-new".into(), renamed);
        check_ids(&e2, std::iter::once(&lock)).unwrap();
    }

    #[test]
    fn pdf_names() {
        let d = Path::new("PDFs");
        assert_eq!(pdf(d, "midterm", 1, "A", "print"), d.join("midterm.pdf"));
        assert_eq!(pdf(d, "midterm", 1, "A", "sol"), d.join("midterm-sol.pdf"));
        assert_eq!(pdf(d, "midterm", 3, "B", "print"), d.join("midterm-B.pdf"));
        assert_eq!(
            pdf(d, "midterm", 3, "C", "sol"),
            d.join("midterm-C-sol.pdf")
        );
    }

    fn dated(date: Option<&str>, drawn: &str, ids: &[&str]) -> Entry {
        Entry {
            date: date.map(Into::into),
            drawn: Some(drawn.into()),
            draws: vec![ids.iter().map(|s| s.to_string()).collect()],
            ..Entry::default()
        }
    }

    #[test]
    fn terms_are_ordered_by_their_first_exam() {
        let mut w26 = Lock::empty();
        w26.exams.insert(
            "midterm".into(),
            dated(Some("2026-02-20"), "2026-01-10", &["a1"]),
        );
        w26.exams
            .insert("final".into(), dated(None, "2026-04-01", &["a2"]));

        let mut w27 = Lock::empty();
        w27.exams
            .insert("midterm".into(), dated(None, "2027-01-05", &["a3"]));

        // A newer term freezes W2026 only once one of its exams is past its date.
        let w26_start = started(&w26).unwrap();
        assert_eq!(w26_start, "2026-02-20");
        let siblings = vec![("W2027".to_string(), w27.clone())];
        assert_eq!(newer_term(&w26_start, &siblings), None);

        let mut w27_given = w27.clone();
        w27_given.exams.insert(
            "quiz".into(),
            dated(Some("2026-06-01"), "2026-05-01", &["a4"]),
        );
        let siblings = vec![("W2027".to_string(), w27_given)];
        assert_eq!(
            newer_term(&w26_start, &siblings),
            Some(("W2027".into(), "2026-06-01".into()))
        );

        let older = [("W2026".to_string(), w26.clone())];
        assert_eq!(newer_term("2027-02-01", &older), None);

        // Past exams come only from terms older than this one.
        let terms = [
            ("W2026".to_string(), w26.clone()),
            ("W2027".to_string(), w27),
        ];
        let labels = |memory, ours| {
            past_exams(&terms, memory, ours)
                .into_iter()
                .map(|p| p.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(None, "2099-01-01"),
            ["W2027/midterm", "W2026/final", "W2026/midterm"]
        );
        assert_eq!(labels(Some(1), "2099-01-01"), ["W2027/midterm"]);
        assert!(labels(Some(0), "2099-01-01").is_empty());
        assert_eq!(labels(None, "2026-12-01"), ["W2026/final", "W2026/midterm"]);

        let used = used_this_term(&w26, "final");
        assert_eq!(used.get("a1").map(String::as_str), Some("midterm"));
        assert!(!used.contains_key("a2"));
    }
}
