//! `sortes build`: draw if needed, write the lock, render the PDFs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

use crate::draw::{self, fmt_points, plural, Edits, Exam, Outcome, Past, Shape};
use crate::lock::{self, Entry, Key, Lock, Versions};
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

    // Once a newer term has started, this term is a record: nothing in it changes.
    if let Some(newer) = newer_term(&lock, &siblings) {
        return past_term(&files, recorded.is_some(), &newer);
    }

    if seed.is_some() && !redraw && recorded.is_some() {
        bail!("--seed only applies to a new draw; add --redraw to draw again with it.");
    }

    let exam = typst::query(&files.exam, &files.root, &files.stem).and_then(Exam::from_metadata)?;
    if let Some(entry) = recorded.as_mut() {
        postpone(entry, &exam, &files.stem);
    }

    // A given exam: what students hold can't change.
    if let Some(entry) = recorded.as_ref().filter(|e| e.given()) {
        let stem = &files.stem;

        if redraw {
            bail!(
                "{stem} was given on {}, so it can't be drawn again.\nTo make a new exam from it, copy {stem}.typ to a new name.",
                entry.date.clone().unwrap_or_default()
            );
        }

        same_requests(&exam, entry, stem)?;
        check_ids(&exam, all_locks(&lock, &siblings))?;

        let entry = given(&files, &exam, entry);
        lock.exams.insert(stem.clone(), entry);
        lock.write(&files.lock)?;

        // The solutions follow the fixes; the printed copies stay as given.
        render(&files, &exam, &["sol"])?;
        eprintln!("    {}", list(&files, &exam, "sol"));
        return Ok(());
    }

    check_ids(&exam, all_locks(&lock, &siblings))?;

    let old = if redraw { None } else { recorded };
    let seed = seed
        .or(old.as_ref().and_then(|e| e.seed))
        .or(exam.seed)
        .unwrap_or_else(draw::new_seed);

    let entry = draw_exam(&files, &exam, old.as_ref(), &lock, &siblings, seed)?;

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

    // The folder once, then just the file names.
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

/// An exam in a past term: it stays as recorded, and the term gets no new ones.
fn past_term(f: &Files, recorded: bool, newer: &str) -> Result<()> {
    if !recorded {
        let term = std::path::absolute(&f.dir)?
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        bail!("{term} is a past term ({newer} is newer), so it can't get new exams.\nMake new exams in {newer}.");
    }

    ui::ok(&format!(
        "{} is from a past term ({newer} is newer), so it stays as recorded. Its PDFs are in {}.",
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

    entry
        .versions
        .values_mut()
        .flatten()
        .flatten()
        .for_each(|p| p.paper = None);
}

/// A given exam renders its recorded questions by the position of each
/// #draw/#pick, so those and the versions must stay as they were.
fn same_requests(exam: &Exam, entry: &Entry, stem: &str) -> Result<()> {
    let what = if exam.raw_requests != entry.requests {
        "its #draw/#pick lines"
    } else if exam.versions != entry.versions.len() {
        "its versions:"
    } else {
        return Ok(());
    };

    bail!(
        "{stem} was given on {}; {what} can't change.\nUndo the change, or copy {stem}.typ to a new name for a new exam.",
        entry.date.clone().unwrap_or_default()
    );
}

/// A given exam after bank fixes: the paper stays, the key follows the fixes.
/// Reports how the key changed and returns the updated entry.
fn given(f: &Files, exam: &Exam, entry: &Entry) -> Entry {
    let (paper, key) = on_paper(entry, exam);

    ui::ok(&format!(
        "{} was given on {}; its questions stay as printed",
        f.stem,
        entry.date.clone().unwrap_or_default()
    ));

    for m in key_changes(&f.stem, exam.versions, &recorded_key(entry), &key, &f.pdfs) {
        ui::note(&m);
    }

    // Questions retired since: their answers on the paper still count.
    for (v, blocks) in &entry.versions {
        let retired: Vec<String> = blocks
            .iter()
            .flatten()
            .enumerate()
            .filter(|(_, p)| !exam.bank.contains_key(&p.id))
            .map(|(k, p)| {
                let letter = key
                    .get(v)
                    .and_then(|l| l.get(k))
                    .cloned()
                    .unwrap_or_default();
                format!("{} <{}> is {letter}", k + 1, p.id)
            })
            .collect();

        if !retired.is_empty() {
            ui::note(&format!(
                "Retired since the exam, answers on the paper in version {v}: {}",
                retired.join(", ")
            ));
        }
    }

    Entry {
        key,
        versions: paper,
        ..entry.clone()
    }
}

/// Draw the exam, keeping what `old` drew where it still fits, report what
/// happened, and return the lock entry.
fn draw_exam(
    f: &Files,
    exam: &Exam,
    old: Option<&Entry>,
    lock: &Lock,
    siblings: &[(String, Lock)],
    seed: u64,
) -> Result<Entry> {
    let term = used_this_term(lock, &f.stem);
    let past = past_exams(siblings, exam.memory);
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

    report_draw(f, exam, &entry, &outcome, seed)?;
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

/// The summary line, what was drawn, and the expected repeats from past terms.
fn report_draw(f: &Files, exam: &Exam, entry: &Entry, outcome: &Outcome, seed: u64) -> Result<()> {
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
        ui::note(&format!(
            "About {expected:.1} of {n} questions are expected to repeat from {terms}, more than the {}% you allow. Write more questions, or remember fewer terms with memory:.{avoided}",
            fmt_points(exam.repeats * 100.0)
        ));
    } else {
        ui::ok(&format!(
            "{expected:.1} expected repeats from {terms}{avoided}"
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

/// This folder's lock and its siblings', for the ID rename guard.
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

/// A given exam after bank fixes: for each printed question, which of
/// today's choices sits at each printed position (none if removed), and the key
/// that gives for the paper.
fn on_paper(e: &Entry, exam: &Exam) -> (Versions, Key) {
    let before = recorded_key(e);
    let mut keys = BTreeMap::new();
    let mut versions = e.versions.clone();
    for (v, blocks) in versions.iter_mut() {
        let mut key = Vec::new();
        for (k, p) in blocks.iter_mut().flatten().enumerate() {
            let old_letters = before
                .get(v)
                .and_then(|l| l.get(k))
                .cloned()
                .unwrap_or_default();
            let (Some(was), Some(q)) = (e.shapes.get(&p.id), exam.bank.get(&p.id)) else {
                key.push(old_letters);
                continue;
            };

            let now = Shape::of(q);
            let mut used = vec![false; q.choices];
            let mut paper: Vec<Option<usize>> = p
                .perm
                .iter()
                .map(|&j| {
                    let k = (0..q.choices)
                        .find(|&k| !used[k] && was.texts.get(j) == Some(&now.texts[k]))?;
                    used[k] = true;
                    Some(k)
                })
                .collect();

            // A reworded choice stays in its place.
            for (slot, &j) in paper.iter_mut().zip(&p.perm) {
                if slot.is_none()
                    && j < q.choices
                    && !used[j]
                    && !was.texts.contains(&now.texts[j])
                    && was.reworded(&now, j)
                {
                    used[j] = true;
                    *slot = Some(j);
                }
            }

            let letters: String = paper
                .iter()
                .enumerate()
                .filter(|(_, c)| c.is_some_and(|c| q.correct.contains(&c)))
                .map(|(i, _)| (b'A' + i as u8) as char)
                .collect();
            key.push(if letters.is_empty() && q.choices > 0 {
                old_letters
            } else {
                letters
            });

            let identity = paper
                .iter()
                .enumerate()
                .all(|(i, c)| *c == p.perm.get(i).copied())
                && was.same(&now);
            p.paper = if identity { None } else { Some(paper) };
        }
        keys.insert(v.clone(), key);
    }

    (versions, keys)
}

/// Which question numbers' answers changed, one message per version.
fn key_changes(stem: &str, versions: usize, old: &Key, new: &Key, pdfs: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let show = |s: &String| {
        if s.is_empty() {
            "written".to_string()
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

/// Lock files of the sibling folders (other terms), with the folder names.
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

/// When a term started: the date of its first exam.
fn started(lock: &Lock) -> Option<String> {
    lock.exams.values().filter_map(|e| e.when().cloned()).min()
}

/// A sibling term that started after this one, if any.
fn newer_term(lock: &Lock, siblings: &[(String, Lock)]) -> Option<String> {
    let ours = started(lock)?;
    siblings
        .iter()
        .find(|(_, l)| started(l).is_some_and(|d| d > ours))
        .map(|(name, _)| name.clone())
}

/// Question IDs used by the other exams in this folder's lock, mapped to the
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

/// Exams in the `memory` most recent other terms (all of them for none),
/// newest first.
fn past_exams(siblings: &[(String, Lock)], memory: Option<usize>) -> Vec<Past> {
    // The remembered terms: the most recent first.
    let mut terms: Vec<&(String, Lock)> = siblings.iter().collect();
    terms.sort_by_key(|(_, lock)| std::cmp::Reverse(started(lock)));
    terms.truncate(memory.unwrap_or(terms.len()));

    let mut found: Vec<(Option<String>, Past)> = Vec::new();
    for (folder, lock) in terms {
        for (name, e) in &lock.exams {
            let ids = e.ids().cloned().collect();
            found.push((
                e.when().cloned(),
                Past {
                    label: format!("{folder}/{name}"),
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
    use crate::testing::{build, draw_req, exam, pick_req, question, section};

    fn given_exam() -> (Exam, Entry) {
        let e = exam(
            vec![question("q", "a", 4, &[1]), question("r", "a", 4, &[2])],
            vec![pick_req(&["q", "r"])],
            2,
            None,
        );
        let entry = build(&e, None, 6);
        (e, entry)
    }

    fn edited(e: &Exam, id: &str, edit: impl FnOnce(&mut Question)) -> Exam {
        let mut out = exam(
            e.bank.values().cloned().collect(),
            e.raw_requests.clone(),
            e.versions,
            e.points,
        );
        edit(out.bank.get_mut(id).unwrap());
        out
    }

    /// The position at which version `v` printed choice `j` of `q`.
    fn printed_at(entry: &Entry, v: &str, j: usize) -> usize {
        entry.versions[v][0][0]
            .perm
            .iter()
            .position(|&x| x == j)
            .unwrap()
    }

    fn letter(i: usize) -> String {
        ((b'A' + i as u8) as char).to_string()
    }

    use crate::draw::Question;

    #[test]
    fn unchanged_bank_leaves_the_paper_alone() {
        let (e, entry) = given_exam();
        let (paper, key) = on_paper(&entry, &e);
        assert_eq!(key, entry.key);
        assert!(paper
            .values()
            .flatten()
            .flatten()
            .all(|p| p.paper.is_none()));
    }

    #[test]
    fn moved_answer_after_the_exam_changes_the_key_for_the_paper() {
        let (e, entry) = given_exam();
        let e2 = edited(&e, "q", |q| q.correct = vec![3]);
        let (paper, key) = on_paper(&entry, &e2);

        for v in ["A", "B"] {
            assert_eq!(key[v][0], letter(printed_at(&entry, v, 3)));
            assert_eq!(key[v][1], entry.key[v][1]);

            // The printed order stays.
            assert_eq!(paper[v][0][0].perm, entry.versions[v][0][0].perm);
            assert_eq!(
                paper[v][0][0].paper.as_deref(),
                Some(
                    &entry.versions[v][0][0]
                        .perm
                        .iter()
                        .map(|&j| Some(j))
                        .collect::<Vec<_>>()[..]
                )
            );
        }
    }

    #[test]
    fn dropped_choice_after_the_exam_keeps_the_paper_and_key() {
        let (e, entry) = given_exam();
        // Drop choice 0 ("alpha"), not the answer: today's indices shift down.
        let e2 = edited(&e, "q", |q| {
            q.choices = 3;
            q.plains.remove(0);
            q.texts.remove(0);
            q.correct = vec![0];
        });
        let (paper, key) = on_paper(&entry, &e2);

        for v in ["A", "B"] {
            assert_eq!(key[v], entry.key[v]);

            let map = paper[v][0][0].paper.clone().unwrap();
            let perm = &entry.versions[v][0][0].perm;
            for (i, &j) in perm.iter().enumerate() {
                assert_eq!(map[i], j.checked_sub(1));
            }
        }
    }

    #[test]
    fn dropped_answer_after_the_exam_keeps_the_recorded_letter() {
        let (e, entry) = given_exam();
        let e2 = edited(&e, "q", |q| {
            q.choices = 3;
            q.plains.remove(1);
            q.texts.remove(1);
            q.correct = vec![];
        });

        let (_, key) = on_paper(&entry, &e2);
        assert_eq!(key, entry.key);
    }

    #[test]
    fn retired_question_keeps_its_letter() {
        let (e, entry) = given_exam();
        let mut e2 = edited(&e, "q", |_| ());
        e2.bank.remove("q");

        let (_, key) = on_paper(&entry, &e2);
        assert_eq!(key, entry.key);
    }

    #[test]
    fn reworded_choice_after_the_exam_stays_in_its_place() {
        let (e, entry) = given_exam();
        let e2 = edited(&e, "q", |q| {
            q.plains[1] = "q choice bravo improved".into();
            q.texts[1] = "[q choice bravo improved]".into();
        });

        let (paper, key) = on_paper(&entry, &e2);
        assert_eq!(key, entry.key);

        let perm = &entry.versions["A"][0][0].perm;
        assert_eq!(
            paper["A"][0][0].paper,
            Some(perm.iter().map(|&j| Some(j)).collect())
        );
    }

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
            ["Answer key changed in version A: 2 B→C, 4 written→B"]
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

        let siblings = vec![("W2027".to_string(), w27.clone())];
        assert_eq!(newer_term(&w26, &siblings), Some("W2027".into()));
        assert_eq!(
            newer_term(&w27, &[("W2026".to_string(), w26.clone())]),
            None
        );
        assert_eq!(newer_term(&Lock::empty(), &siblings), None);

        let terms = [
            ("W2026".to_string(), w26.clone()),
            ("W2027".to_string(), w27),
        ];
        let labels = |memory| {
            past_exams(&terms, memory)
                .into_iter()
                .map(|p| p.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(None),
            ["W2027/midterm", "W2026/final", "W2026/midterm"]
        );
        assert_eq!(labels(Some(1)), ["W2027/midterm"]);
        assert!(labels(Some(0)).is_empty());

        let used = used_this_term(&w26, "final");
        assert_eq!(used.get("a1").map(String::as_str), Some("midterm"));
        assert!(!used.contains_key("a2"));
    }
}
