//! Choosing questions, splitting points, and shuffling versions.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{anyhow, bail, Context, Result};
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::Deserialize;
use serde_json::Value;

use crate::lock::{Entry, Placed, Versions};

#[derive(Deserialize, Clone)]
pub struct Question {
    pub id: String,
    pub section: Option<String>,
    pub kind: Option<String>,
    pub choices: usize,
    pub correct: Vec<usize>,
    pub points: Option<f64>,
    pub shuffle: bool,
    /// The stem and choices as Typst writes them out.
    #[serde(default)]
    pub stem: String,
    #[serde(default)]
    pub texts: Vec<String>,
    /// Each choice's words.
    #[serde(default)]
    pub plains: Vec<String>,
}

pub enum Request {
    Draw {
        section: String,
        n: usize,
        min: BTreeMap<String, usize>,
    },
    Pick {
        ids: Vec<String>,
    },
}

impl Request {
    fn size(&self) -> usize {
        match self {
            Request::Draw { n, .. } => *n,
            Request::Pick { ids } => ids.len(),
        }
    }

    fn describe(&self) -> String {
        match self {
            Request::Draw { section, n, .. } => format!("#draw(<{section}>, {n})"),
            Request::Pick { ids } => {
                let ids: Vec<_> = ids.iter().map(|i| format!("<{i}>")).collect();
                format!("#pick({})", ids.join(", "))
            }
        }
    }
}

pub struct Exam {
    pub title: Option<String>,
    pub versions: usize,
    pub points: Option<f64>,
    pub seed: Option<u64>,
    pub max_run: usize,
    /// The day of the exam, if the file says.
    pub date: Option<String>,
    /// Share of the exam that may be expected to repeat from past terms.
    pub repeats: f64,
    /// How many of the most recent past terms count for repeats; none for all.
    pub memory: Option<usize>,
    pub bank: BTreeMap<String, Question>,
    pub requests: Vec<Request>,
    /// The requests as Typst reported them, for comparing with the lock.
    pub raw_requests: Vec<Value>,
}

#[derive(Deserialize)]
struct ExamMeta {
    title: Option<String>,
    versions: usize,
    points: Option<f64>,
    seed: Option<u64>,
    #[serde(rename = "max-run")]
    max_run: usize,
    #[serde(default)]
    repeats: Option<f64>,
    #[serde(default)]
    memory: Option<usize>,
    #[serde(default)]
    date: Option<String>,
    questions: Vec<Question>,
}

impl Exam {
    pub fn from_metadata(items: Vec<Value>) -> Result<Exam> {
        let mut meta = None;
        let mut requests = Vec::new();
        let mut raw_requests = Vec::new();

        for item in items {
            match item.get("sortes-tag").and_then(Value::as_str) {
                Some("exam") => meta = Some(serde_json::from_value::<ExamMeta>(item)?),
                Some("draw") => {
                    let section = item["section"].as_str().unwrap_or_default().to_string();
                    let n = item["n"]
                        .as_u64()
                        .context("#draw needs a number of questions")?
                        as usize;
                    let min = serde_json::from_value(item["min"].clone()).with_context(|| {
                        format!("#draw(<{section}>, {n}) needs whole numbers in min:, like min: (compute: 2)")
                    })?;
                    requests.push(Request::Draw { section, n, min });
                    raw_requests.push(item);
                }
                Some("pick") => {
                    let ids = serde_json::from_value(item["ids"].clone())?;
                    requests.push(Request::Pick { ids });
                    raw_requests.push(item);
                }
                _ => {}
            }
        }

        let meta = meta.ok_or_else(|| {
            anyhow!("this file isn't a sortes exam.\nAdd  #show: sortes.with(bank: include \"bank.typ\", lock: json(\"sortes.lock\"))")
        })?;
        Ok(Exam {
            title: meta.title,
            versions: meta.versions,
            points: meta.points,
            seed: meta.seed,
            max_run: meta.max_run.max(1),
            repeats: meta.repeats.unwrap_or(0.1),
            memory: meta.memory,
            date: meta.date,
            bank: meta
                .questions
                .into_iter()
                .map(|q| (q.id.clone(), q))
                .collect(),
            requests,
            raw_requests,
        })
    }

    pub fn version_names(&self) -> Vec<String> {
        (0..self.versions)
            .map(|i| ((b'A' + i as u8) as char).to_string())
            .collect()
    }
}

fn rng(seed: u64, stream: u64) -> ChaCha8Rng {
    let mut r = ChaCha8Rng::seed_from_u64(seed);
    r.set_stream(stream);
    r
}

/// A past exam whose questions may be avoided, e.g. "W2026/midterm".
pub struct Past {
    pub label: String,
    pub ids: HashSet<String>,
}

pub struct Outcome {
    pub draws: Vec<Vec<String>>,
    /// Sections drawn anew in this build.
    pub fresh: Vec<String>,
    /// Past exams whose questions were avoided.
    pub avoided: Vec<String>,
    /// Expected number of questions repeating from past terms, if anything
    /// was drawn and there is a past.
    pub expected: Option<f64>,
    /// True if even avoiding every past exam couldn't meet the threshold.
    pub over: bool,
}

/// Choose questions for every request.
///
/// Draws unchanged since `old` keep their questions, also when only their
/// section label was renamed. A draw that lost some
/// (renamed or deleted from the bank) or whose count or minimums changed keeps
/// what still fits and draws only the difference.
/// Questions in `term` (other exams this term, mapped to the exam's name) are
/// never drawn. Questions from `past` exams (newest first) are avoided only as
/// far as needed to keep the expected repeats under the exam's threshold.
pub fn draw(
    exam: &Exam,
    old: Option<&Entry>,
    term: &HashMap<String, String>,
    past: &[Past],
    seed: u64,
) -> Result<Outcome> {
    let mut out: Vec<Option<Vec<String>>> = vec![None; exam.requests.len()];
    let mut chosen = HashSet::new();
    take_picks(exam, &mut out, &mut chosen)?;
    let prefill = match old {
        Some(old) => keep_draws(exam, old, term, &mut out, &mut chosen),
        None => HashMap::new(),
    };

    let fresh: Vec<usize> = (0..exam.requests.len())
        .filter(|&i| out[i].is_none())
        .collect();
    let fresh_sections = describe_fresh(exam, &fresh, &prefill);
    if fresh.is_empty() {
        let draws = out.into_iter().map(Option::unwrap_or_default).collect();
        return Ok(Outcome {
            draws,
            fresh: fresh_sections,
            avoided: vec![],
            expected: None,
            over: false,
        });
    }

    let total: usize = exam.requests.iter().map(Request::size).sum();
    let limit = exam.repeats * total as f64;
    let (b, picked, expected) =
        avoid_past(exam, &fresh, &prefill, &chosen, term, past, limit, seed)?;
    for (&i, ids) in fresh.iter().zip(picked) {
        out[i] = Some(ids);
    }

    Ok(Outcome {
        draws: out.into_iter().map(Option::unwrap_or_default).collect(),
        fresh: fresh_sections,
        avoided: relevant_past(exam, &fresh, &past[..b]),
        expected: if past.is_empty() {
            None
        } else {
            Some(expected)
        },
        over: expected > limit + 1e-9,
    })
}

/// Fill in the #pick requests, checking their IDs.
fn take_picks(
    exam: &Exam,
    out: &mut [Option<Vec<String>>],
    chosen: &mut HashSet<String>,
) -> Result<()> {
    for (i, req) in exam.requests.iter().enumerate() {
        let Request::Pick { ids } = req else { continue };
        for id in ids {
            if !exam.bank.contains_key(id) {
                bail!(
                    "there's no question <{id}> in the bank ({})",
                    req.describe()
                );
            }
            if !chosen.insert(id.clone()) {
                bail!("<{id}> is picked twice in this exam");
            }
        }
        out[i] = Some(ids.clone());
    }
    Ok(())
}

/// Keep earlier draws: first those whose #draw call is unchanged, wherever
/// it moved, then those whose section was renamed (all their questions are
/// in the new one), then those from the same section whose count or
/// minimums changed. A draw kept whole goes into `out`; one that has to draw
/// more returns what it keeps.
fn keep_draws(
    exam: &Exam,
    old: &Entry,
    term: &HashMap<String, String>,
    out: &mut [Option<Vec<String>>],
    chosen: &mut HashSet<String>,
) -> HashMap<usize, Vec<String>> {
    #[derive(PartialEq)]
    enum Match {
        Exact,
        Renamed,
        Section,
    }

    let mut prefill = HashMap::new();
    let mut spare: Vec<(&Value, &Vec<String>)> = old
        .requests
        .iter()
        .zip(&old.draws)
        .filter(|(r, _)| r.get("sortes-tag").and_then(Value::as_str) == Some("draw"))
        .collect();

    for pass in [Match::Exact, Match::Renamed, Match::Section] {
        for (i, req) in exam.requests.iter().enumerate() {
            let Request::Draw { section, n, .. } = req else {
                continue;
            };
            if out[i].is_some() || prefill.contains_key(&i) {
                continue;
            }

            let raw = &exam.raw_requests[i];
            let in_new_section = |ids: &Vec<String>| {
                ids.iter().all(|id| {
                    exam.bank.get(id).and_then(|q| q.section.as_deref()) == Some(section.as_str())
                })
            };
            let Some(k) = spare.iter().position(|(r, ids)| match pass {
                Match::Exact => *r == raw,
                Match::Renamed => {
                    let mut r = (*r).clone();
                    r["section"] = raw["section"].clone();
                    r == *raw && in_new_section(ids)
                }
                Match::Section => {
                    r.get("section").and_then(Value::as_str) == Some(section.as_str())
                }
            }) else {
                continue;
            };

            let (_, ids) = spare.remove(k);
            let mut valid: Vec<String> = ids
                .iter()
                .filter(|id| {
                    exam.bank.contains_key(*id) && !chosen.contains(*id) && !term.contains_key(*id)
                })
                .cloned()
                .collect();
            valid.truncate(*n);
            chosen.extend(valid.iter().cloned());

            if pass != Match::Section && valid.len() == ids.len() {
                out[i] = Some(valid);
            } else {
                prefill.insert(i, valid);
            }
        }
    }
    prefill
}

/// The sections drawn anew, as the build reports them.
fn describe_fresh(
    exam: &Exam,
    fresh: &[usize],
    prefill: &HashMap<usize, Vec<String>>,
) -> Vec<String> {
    fresh
        .iter()
        .map(|&i| match (&exam.requests[i], prefill.get(&i)) {
            (Request::Draw { section, n, .. }, Some(kept)) => match n.saturating_sub(kept.len()) {
                0 => format!("<{section}> (kept {n})"),
                k => format!("<{section}> ({k} new)"),
            },
            (Request::Draw { section, .. }, None) => format!("<{section}>"),
            (Request::Pick { .. }, _) => unreachable!(),
        })
        .collect()
}

/// Draw the `fresh` requests, avoiding the newest past exams one by one until
/// the expected repeats fit under `limit`. Returns how many past exams were
/// avoided, the draws, and the expected repeats.
#[allow(clippy::too_many_arguments)]
fn avoid_past(
    exam: &Exam,
    fresh: &[usize],
    prefill: &HashMap<usize, Vec<String>>,
    chosen: &HashSet<String>,
    term: &HashMap<String, String>,
    past: &[Past],
    limit: f64,
    seed: u64,
) -> Result<(usize, Vec<Vec<String>>, f64)> {
    // How long ago each past question was last used: 0 for the newest exam.
    let mut age: HashMap<String, usize> = HashMap::new();
    for (k, p) in past.iter().enumerate() {
        for id in &p.ids {
            age.entry(id.clone()).or_insert(k);
        }
    }

    let mut best: Option<(usize, Vec<Vec<String>>, f64)> = None;
    for b in 0..=past.len() {
        let avoid: HashSet<String> = past[..b]
            .iter()
            .flat_map(|p| p.ids.iter().cloned())
            .collect();
        let history: HashSet<String> = past[b..]
            .iter()
            .flat_map(|p| p.ids.iter().cloned())
            .collect();
        let (picked, expected) = sample(
            exam, fresh, prefill, chosen, &avoid, &history, &age, term, seed,
        )?;

        // On a tie, avoiding more wins: then unavoidable repeats come from the
        // oldest exams.
        if best.as_ref().is_none_or(|(_, _, e)| expected <= *e + 1e-9) {
            best = Some((b, picked, expected));
        }
        if expected <= limit + 1e-9 {
            break;
        }
    }
    Ok(best.expect("at least one attempt"))
}

/// The avoided past exams worth naming: those that share a section with what
/// was drawn.
fn relevant_past(exam: &Exam, fresh: &[usize], avoided: &[Past]) -> Vec<String> {
    let drawn: HashSet<&str> = fresh
        .iter()
        .filter_map(|&i| match &exam.requests[i] {
            Request::Draw { section, .. } => Some(section.as_str()),
            Request::Pick { .. } => None,
        })
        .collect();
    let section_of = |id: &String| exam.bank.get(id).and_then(|q| q.section.as_deref());

    avoided
        .iter()
        .filter(|p| {
            p.ids
                .iter()
                .any(|id| section_of(id).is_some_and(|s| drawn.contains(s)))
        })
        .map(|p| p.label.clone())
        .collect()
}

/// Draw the `fresh` requests, starting from their `prefill`. Never takes
/// questions already `chosen` or used this `term`. Takes questions in `avoid`
/// only when nothing else is left. Returns the draws and the expected number
/// of questions that come from past exams.
#[allow(clippy::too_many_arguments)]
fn sample(
    exam: &Exam,
    fresh: &[usize],
    prefill: &HashMap<usize, Vec<String>>,
    chosen: &HashSet<String>,
    avoid: &HashSet<String>,
    history: &HashSet<String>,
    age: &HashMap<String, usize>,
    term: &HashMap<String, String>,
    seed: u64,
) -> Result<(Vec<Vec<String>>, f64)> {
    let mut chosen = chosen.clone();
    let mut expected = 0.0;
    let mut out = Vec::new();

    for &i in fresh {
        let req = &exam.requests[i];
        let Request::Draw { section, n, min } = req else {
            unreachable!()
        };
        let mut picked: Vec<String> = prefill.get(&i).cloned().unwrap_or_default();
        let kept = picked.len();
        let need = n.saturating_sub(kept);

        let in_section: Vec<&Question> = exam
            .bank
            .values()
            .filter(|q| q.section.as_deref() == Some(section))
            .collect();
        if in_section.is_empty() {
            bail!(
                "there's no section <{section}> in the bank.\nLabel a heading in the bank:  = Title <{section}>"
            );
        }
        let open: Vec<&Question> = in_section
            .iter()
            .copied()
            .filter(|q| !term.contains_key(&q.id) && !chosen.contains(&q.id))
            .collect();
        if open.len() < need {
            return Err(too_few(
                req,
                &in_section,
                open.len(),
                &picked,
                term,
                &chosen,
            ));
        }

        // Preferred questions first, each group in random order; avoided ones
        // only fill what the preferred can't.
        let mut r = rng(seed, i as u64);
        let mut preferred: Vec<&Question> = open
            .iter()
            .copied()
            .filter(|q| !avoid.contains(&q.id))
            .collect();
        let mut fallback: Vec<&Question> = open
            .iter()
            .copied()
            .filter(|q| avoid.contains(&q.id))
            .collect();
        preferred.shuffle(&mut r);
        fallback.shuffle(&mut r);
        // Repeats that can't be avoided come from the oldest past exams first.
        fallback.sort_by_key(|q| std::cmp::Reverse(age.get(&q.id).copied().unwrap_or(0)));

        let old = preferred.iter().filter(|q| history.contains(&q.id)).count();
        expected += if preferred.len() >= need {
            need as f64 * old as f64 / preferred.len().max(1) as f64
        } else {
            old as f64 + (need - preferred.len()) as f64
        };
        let order: Vec<&Question> = preferred.into_iter().chain(fallback).collect();

        meet_minimums(exam, req, &in_section, &order, &mut picked)?;
        drop_spare_kept(exam, min, kept, *n, &mut picked);
        if picked.len() > *n {
            bail!(
                "{} asks for more minimum questions than {n} in total",
                req.describe()
            );
        }
        for q in &order {
            if picked.len() == *n {
                break;
            }
            if !picked.contains(&q.id) {
                picked.push(q.id.clone());
            }
        }

        chosen.extend(picked.iter().cloned());
        out.push(picked);
    }
    Ok((out, expected))
}

/// Why a section can't fill a draw, and the fix. Questions the draw already
/// `kept` count as available to it.
fn too_few(
    req: &Request,
    in_section: &[&Question],
    open: usize,
    kept: &[String],
    term: &HashMap<String, String>,
    chosen: &HashSet<String>,
) -> anyhow::Error {
    let Request::Draw { section, n, .. } = req else {
        unreachable!()
    };
    let open = open + kept.len();

    let mut why = Vec::new();
    let mut by_exam: BTreeMap<&str, usize> = BTreeMap::new();
    for q in in_section {
        if let Some(e) = term.get(&q.id) {
            *by_exam.entry(e).or_default() += 1;
        }
    }
    for (e, k) in by_exam {
        why.push(format!("{k} are in {e}"));
    }
    let taken = in_section
        .iter()
        .filter(|q| chosen.contains(&q.id) && !term.contains_key(&q.id) && !kept.contains(&q.id))
        .count();
    if taken > 0 {
        why.push(format!("{taken} are elsewhere in this exam"));
    }

    let why = if why.is_empty() {
        String::new()
    } else {
        format!(" ({})", why.join(", "))
    };
    anyhow!(
        "<{section}> has {open} unused {}{why}; {} asks for {n}.\nWrite {} more, or draw fewer.",
        plural(open, "question"),
        req.describe(),
        n - open
    )
}

/// Add questions from `order` until every `min:` kind is met.
fn meet_minimums(
    exam: &Exam,
    req: &Request,
    in_section: &[&Question],
    order: &[&Question],
    picked: &mut Vec<String>,
) -> Result<()> {
    let Request::Draw { section, min, .. } = req else {
        unreachable!()
    };

    for (kind, k) in min {
        if !in_section.iter().any(|q| q.kind.as_deref() == Some(kind)) {
            let mut kinds: Vec<&str> = in_section
                .iter()
                .filter_map(|q| q.kind.as_deref())
                .collect();
            kinds.sort();
            kinds.dedup();
            let known = if kinds.is_empty() {
                "none of its questions has a kind".to_string()
            } else {
                format!("its kinds are {}", kinds.join(", "))
            };
            bail!("no question in <{section}> has kind \"{kind}\"; {known}.");
        }

        let have = picked
            .iter()
            .filter(|id| exam.bank[*id].kind.as_deref() == Some(kind))
            .count();
        let more: Vec<String> = order
            .iter()
            .filter(|q| q.kind.as_deref() == Some(kind) && !picked.contains(&q.id))
            .map(|q| q.id.clone())
            .take(k.saturating_sub(have))
            .collect();
        if have + more.len() < *k {
            bail!(
                "<{section}> has {} unused {} of kind \"{kind}\"; {} asks for at least {k}.",
                have + more.len(),
                plural(have + more.len(), "question"),
                req.describe()
            );
        }
        picked.extend(more);
    }
    Ok(())
}

/// Minimums may push kept questions over the count: drop the first `kept`
/// that no minimum needs, last first.
fn drop_spare_kept(
    exam: &Exam,
    min: &BTreeMap<String, usize>,
    kept: usize,
    n: usize,
    picked: &mut Vec<String>,
) {
    let mut k = kept;
    while picked.len() > n && k > 0 {
        k -= 1;
        let kind = exam.bank[&picked[k]].kind.clone();
        let needed = kind.as_ref().is_some_and(|kd| {
            let have = picked
                .iter()
                .filter(|id| exam.bank[*id].kind.as_ref() == Some(kd))
                .count();
            min.get(kd).is_some_and(|m| have <= *m)
        });
        if !needed {
            picked.remove(k);
        }
    }
}

/// A number as people write it: `7`, not `7.000000000000001` or `7.0`.
pub fn fmt_points(p: f64) -> String {
    let p = (p * 1e6).round() / 1e6;
    if p.fract() == 0.0 {
        format!("{}", p as i64)
    } else {
        format!("{p}")
    }
}

pub fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        word.to_string()
    } else {
        format!("{word}s")
    }
}

/// Points per question. Questions with their own `points:` keep them; the rest
/// share what's left of the exam total in half-point steps. Questions kept from
/// `old` keep their points where the split allows, so a replacement takes the
/// points of the question it replaces. Also returns a note when the share isn't
/// even.
pub fn points(
    exam: &Exam,
    draws: &[Vec<String>],
    old: Option<&Entry>,
) -> Result<(BTreeMap<String, f64>, Option<String>)> {
    let ids: Vec<&String> = draws.iter().flatten().collect();
    let mut out = BTreeMap::new();
    let mut open = Vec::new();
    let mut fixed = 0.0;

    for id in &ids {
        match exam.bank[*id].points {
            Some(p) => {
                fixed += p;
                out.insert((*id).clone(), p);
            }
            None => open.push((*id).clone()),
        }
    }

    let Some(total) = exam.points else {
        return Ok((out, None));
    };
    if open.is_empty() {
        if !ids.is_empty() && (fixed - total).abs() > 1e-9 {
            bail!(
                "every question has its own points, and they add up to {}, not the exam's {}.\nChange points: to {}, or leave it out.",
                fmt_points(fixed),
                fmt_points(total),
                fmt_points(fixed)
            );
        }
        return Ok((out, None));
    }

    let left = total - fixed;
    if left < 0.0 {
        bail!(
            "questions with their own points already add up to {}, more than the exam's {}",
            fmt_points(fixed),
            fmt_points(total)
        );
    }

    let halves = (left * 2.0).round() as i64;
    let base = halves / open.len() as i64;
    let extra = (halves % open.len() as i64) as usize;
    let (hi, lo) = ((base + 1) as f64 / 2.0, base as f64 / 2.0);
    let note = (extra > 0).then(|| {
        format!(
            "{} points don't split evenly over {} questions: {extra} {} {hi}, {} {} {lo}",
            fmt_points(left),
            open.len(),
            if extra == 1 { "gets" } else { "get" },
            open.len() - extra,
            if open.len() - extra == 1 {
                "gets"
            } else {
                "get"
            }
        )
    });

    // The split is `extra` questions at `hi` and the rest at `lo`. Who gets
    // `hi`: first those who had it before, then the rest in order.
    // New questions next, so a replacement takes the points it replaces.
    let had = |id: &String| old.and_then(|o| o.points.get(id)).copied();
    let had_hi = |id: &String| had(id).is_some_and(|p| (p - hi).abs() < 1e-9);
    let mut order: Vec<&String> = open.iter().filter(|id| had_hi(id)).collect();
    order.extend(open.iter().filter(|id| had(id).is_none()));
    order.extend(open.iter().filter(|id| had(id).is_some() && !had_hi(id)));
    for (k, id) in order.into_iter().enumerate() {
        out.insert(id.clone(), if k < extra { hi } else { lo });
    }
    Ok((out, note))
}

/// For each version: per request, the questions in display order with their
/// choice order. Over a version's single-answer questions, the answer letters
/// are a shuffled, evenly balanced set, with no letter more than `max_run`
/// times in a row.
///
/// A draw or pick with the same questions as in `old` keeps its order and
/// choice orders, matching what was printed. A question edited since then keeps
/// its printed choice order as far as the edit allows; the build says which.
/// A new question takes a leaving one's slot and letter.
pub fn versions(
    exam: &Exam,
    draws: &[Vec<String>],
    seed: u64,
    old: Option<&Entry>,
) -> (Versions, Edits) {
    let mut out = BTreeMap::new();
    let mut changed = Edits::default();

    for (v, name) in exam.version_names().into_iter().enumerate() {
        let mut r = rng(seed, 1_000_000 + v as u64);
        let mut fresh = fresh_version(exam, draws, &mut r);
        let Some(o) = old else {
            out.insert(name, fresh);
            continue;
        };
        let Some(blocks) = o.versions.get(&name) else {
            out.insert(name, fresh);
            continue;
        };

        let mut used = vec![false; blocks.len()];
        for (i, ids) in draws.iter().enumerate() {
            // The old block sharing the most questions with this one.
            let set: HashSet<&String> = ids.iter().collect();
            let best = (0..blocks.len())
                .filter(|&j| !used[j])
                .map(|j| (j, blocks[j].iter().filter(|p| set.contains(&p.id)).count()))
                .filter(|&(_, k)| k > 0)
                .max_by_key(|&(_, k)| k);
            let Some((j, _)) = best else { continue };
            used[j] = true;

            let old_ids: HashSet<&String> = blocks[j].iter().map(|p| &p.id).collect();
            // Newcomers, in this version's fresh order.
            let mut newcomers = fresh[i]
                .iter()
                .filter(|p| !old_ids.contains(&p.id))
                .cloned()
                .collect::<Vec<_>>()
                .into_iter();

            let mut block = Vec::new();
            for p in &blocks[j] {
                if set.contains(&p.id) {
                    block.push(keep(exam, o, p, &mut changed));
                } else if let Some(n) = newcomers.next() {
                    // Take the leaving question's slot and, where it fits, its letter.
                    let letter = answer_letter(o, p);
                    let q = &exam.bank[&n.id];
                    block.push(Placed {
                        perm: perm_for(q, letter, &mut r),
                        id: n.id,
                        paper: None,
                    });
                }
            }
            block.extend(newcomers);
            fresh[i] = block;
        }
        out.insert(name, fresh);
    }

    (out, changed)
}

/// Questions edited since the last build, by ID.
#[derive(Default, Debug, PartialEq)]
pub struct Edits {
    /// Every edited question still in the exam.
    pub changed: Vec<String>,
    /// Those with a rewritten choice that had to move to the end.
    pub moved: Vec<String>,
}

/// The letter (position) of `p`'s single answer, by the shape recorded in `o`.
fn answer_letter(o: &Entry, p: &Placed) -> Option<usize> {
    o.shapes
        .get(&p.id)
        .filter(|s| s.correct.len() == 1)
        .and_then(|s| p.perm.iter().position(|&j| j == s.correct[0]))
}

/// `p` as it was. If its question was edited since `o`, the printed choice
/// order is kept as far as the edit allows: choices are followed by their text
/// (or, for a reworded one, by position), a removed choice closes its gap and a
/// new one goes last. A choice rewritten beyond recognition counts as removed
/// and new, so it moves to the end. The answer key follows the edit; the build
/// reports it.
fn keep(exam: &Exam, o: &Entry, p: &Placed, edits: &mut Edits) -> Placed {
    let q = &exam.bank[&p.id];
    let now = Shape::of(q);
    let before = o.shapes.get(&p.id);
    // Locks from before shapes were recorded: trust a perm that still fits.
    let same = before.map_or(o.shapes.is_empty(), |b| b.same(&now));
    if same && p.perm.len() == q.choices {
        return p.clone();
    }

    if !edits.changed.contains(&p.id) {
        edits.changed.push(p.id.clone());
    }

    let n = q.choices;
    if !q.shuffle {
        return Placed {
            id: p.id.clone(),
            perm: (0..n).collect(),
            paper: None,
        };
    }

    let old_texts = before.map(|b| b.texts.as_slice()).unwrap_or(&[]);
    let mut used = vec![false; n];
    let mut slots: Vec<Option<usize>> = p
        .perm
        .iter()
        .map(|&j| {
            let t = old_texts.get(j)?;
            let k = (0..n).find(|&k| !used[k] && &now.texts[k] == t)?;
            used[k] = true;
            Some(k)
        })
        .collect();

    for (slot, &j) in slots.iter_mut().zip(&p.perm) {
        let reworded = old_texts.get(j).is_none_or(|t| !now.texts.contains(t))
            && before.is_none_or(|b| b.reworded(&now, j));
        if slot.is_none() && j < n && !used[j] && reworded {
            used[j] = true;
            *slot = Some(j);
        }
    }

    let rewritten = slots.iter().any(Option::is_none) && used.iter().any(|u| !u);
    if rewritten && !edits.moved.contains(&p.id) {
        edits.moved.push(p.id.clone());
    }

    let mut perm: Vec<usize> = slots.into_iter().flatten().collect();
    perm.extend((0..n).filter(|&k| !used[k]));
    Placed {
        id: p.id.clone(),
        perm,
        paper: None,
    }
}

/// What a lock remembers about each drawn question: enough to notice edits
/// and renames, and to keep the printed choice order through them.
#[derive(serde::Serialize, Deserialize, Clone, PartialEq)]
pub struct Shape {
    pub choices: usize,
    pub correct: Vec<usize>,
    /// Fingerprint of the stem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stem: Option<String>,
    /// Fingerprint of each choice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<String>,
    /// Fingerprints of each choice's words, to tell a reworded choice from a
    /// replaced one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choice_words: Vec<Vec<u32>>,
}

impl Shape {
    pub fn of(q: &Question) -> Shape {
        Shape {
            choices: q.choices,
            correct: q.correct.clone(),
            stem: Some(fingerprint(&q.stem)),
            texts: q.texts.iter().map(|t| fingerprint(t)).collect(),
            choice_words: q.plains.iter().map(|t| words(t)).collect(),
        }
    }

    /// True if choice `j` in `now` reads like a rewording of choice `j` before
    /// (older locks can't tell, so they say yes).
    pub fn reworded(&self, now: &Shape, j: usize) -> bool {
        let (Some(a), Some(b)) = (self.choice_words.get(j), now.choice_words.get(j)) else {
            return true;
        };
        if a.is_empty() || b.is_empty() {
            return true;
        }
        let a: HashSet<&u32> = a.iter().collect();
        let b: HashSet<&u32> = b.iter().collect();
        a.intersection(&b).count() as f64 / a.union(&b).count() as f64 >= 0.4
    }

    /// True if `self` (recorded earlier) still describes `now`. Older locks
    /// recorded no text, so only counts and answers are compared for them.
    pub fn same(&self, now: &Shape) -> bool {
        self.choices == now.choices
            && self.correct == now.correct
            && (self.texts.is_empty() || self.texts == now.texts)
    }
}

/// Fingerprints of the distinct words in `text`.
fn words(text: &str) -> Vec<u32> {
    let mut out: Vec<u32> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(|w| {
            let mut h: u32 = 0x811c_9dc5;
            for b in w.to_lowercase().bytes() {
                h ^= b as u32;
                h = h.wrapping_mul(0x0100_0193);
            }
            h
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A short, stable fingerprint of some text (64-bit FNV-1a).
pub fn fingerprint(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// A choice order for `q`, putting a single answer at `letter` when given and possible.
fn perm_for(q: &Question, letter: Option<usize>, r: &mut ChaCha8Rng) -> Vec<usize> {
    let n = q.choices;
    if n == 0 || !q.shuffle {
        return (0..n).collect();
    }

    if q.correct.len() == 1 {
        let target = letter
            .filter(|&l| l < n)
            .unwrap_or_else(|| r.gen_range(0..n));
        let mut others: Vec<usize> = (0..n).filter(|&j| j != q.correct[0]).collect();
        others.shuffle(r);
        others.insert(target, q.correct[0]);
        return others;
    }

    let mut p: Vec<usize> = (0..n).collect();
    p.shuffle(r);
    p
}

fn fresh_version(exam: &Exam, draws: &[Vec<String>], r: &mut ChaCha8Rng) -> Vec<Vec<Placed>> {
    let blocks: Vec<Vec<String>> = exam
        .requests
        .iter()
        .zip(draws)
        .map(|(req, ids)| {
            let mut ids = ids.clone();
            if matches!(req, Request::Draw { .. }) {
                ids.shuffle(r);
            }
            ids
        })
        .collect();

    let sizes: Vec<usize> = blocks
        .iter()
        .flatten()
        .map(|id| &exam.bank[id])
        .filter(|q| q.shuffle && q.choices > 1 && q.correct.len() == 1)
        .map(|q| q.choices)
        .collect();

    let mut targets = letters(&sizes, exam.max_run, r).into_iter();
    blocks
        .into_iter()
        .map(|ids| {
            ids.into_iter()
                .map(|id| {
                    let q = &exam.bank[&id];
                    let single = q.shuffle && q.choices > 1 && q.correct.len() == 1;
                    let letter = if single { targets.next() } else { None };
                    Placed {
                        perm: perm_for(q, letter, r),
                        id,
                        paper: None,
                    }
                })
                .collect()
        })
        .collect()
}

/// Answer positions for questions with `sizes[i]` choices each: a balanced
/// bag of letters, shuffled until it fits every question and has no run
/// longer than `max_run`.
fn letters(sizes: &[usize], max_run: usize, r: &mut ChaCha8Rng) -> Vec<usize> {
    let Some(&widest) = sizes.iter().max() else {
        return vec![];
    };

    let mut bag: Vec<usize> = (0..sizes.len()).map(|k| k % widest).collect();
    for _ in 0..5_000 {
        bag.shuffle(r);
        // Swap letters a question can't show with ones it can.
        let mut fits = true;
        for i in 0..bag.len() {
            if bag[i] < sizes[i] {
                continue;
            }
            match (0..bag.len()).find(|&j| bag[j] < sizes[i] && bag[i] < sizes[j]) {
                Some(j) => bag.swap(i, j),
                None => fits = false,
            }
        }

        let longest = bag
            .chunk_by(|a, b| a == b)
            .map(<[usize]>::len)
            .max()
            .unwrap_or(0);
        if fits && longest <= max_run {
            return bag;
        }
    }

    sizes.iter().map(|&n| r.gen_range(0..n)).collect()
}

pub fn new_seed() -> u64 {
    rand::thread_rng().gen_range(1..1_000_000_000)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::{build, draw_min, draw_req, exam, pick_req, question, section};

    fn set(ids: &[String]) -> HashSet<&str> {
        ids.iter().map(String::as_str).collect()
    }

    fn none() -> HashMap<String, String> {
        HashMap::new()
    }

    fn err(r: Result<impl Sized>) -> String {
        match r {
            Ok(_) => panic!("expected an error"),
            Err(e) => format!("{e:#}"),
        }
    }

    fn past(label: &str, ids: &[&str]) -> Past {
        Past {
            label: label.into(),
            ids: ids.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// The printed answer letters of one version, in order.
    fn key_of(e: &Entry, version: &str) -> Vec<String> {
        e.letters()[version].clone()
    }

    #[test]
    fn from_metadata_reads_the_exam() {
        let items = vec![
            json!({"sortes-tag": "draw", "section": "a", "n": 2, "min": {"compute": 1}}),
            json!({"sortes-tag": "exam", "title": "Midterm", "versions": 2, "points": 10, "seed": 5,
                   "max-run": 0, "date": "2027-02-26", "memory": 2, "questions": [
                {"id": "q1", "section": "a", "kind": "compute", "choices": 4, "correct": [1],
                 "points": null, "shuffle": true}
            ]}),
            json!({"sortes-tag": "pick", "ids": ["q1"]}),
            json!({"sortes-tag": "q"}),
        ];

        let e = Exam::from_metadata(items).unwrap();
        assert_eq!(e.title.as_deref(), Some("Midterm"));
        assert_eq!(
            (e.versions, e.points, e.seed, e.max_run),
            (2, Some(10.0), Some(5), 1)
        );
        assert_eq!(e.repeats, 0.1);
        assert_eq!(e.memory, Some(2));
        assert_eq!(e.date.as_deref(), Some("2027-02-26"));
        assert_eq!(e.bank["q1"].kind.as_deref(), Some("compute"));

        assert_eq!(e.requests.len(), 2);
        assert_eq!(e.raw_requests.len(), 2);
        assert!(
            matches!(&e.requests[0], Request::Draw { section, n: 2, min } if section == "a" && min["compute"] == 1)
        );
        assert!(matches!(&e.requests[1], Request::Pick { ids } if ids == &["q1"]));
        assert_eq!(e.version_names(), ["A", "B"]);
    }

    #[test]
    fn from_metadata_needs_the_exam_setup() {
        let msg = err(Exam::from_metadata(vec![draw_req("a", 1)]));
        assert!(msg.starts_with("this file isn't a sortes exam."), "{msg}");
    }

    #[test]
    fn draw_minimums_must_be_whole_numbers() {
        let msg = err(Exam::from_metadata(vec![draw_min(
            "a",
            3,
            json!({"compute": 1.5}),
        )]));
        assert!(
            msg.contains("#draw(<a>, 3) needs whole numbers in min:, like min: (compute: 2)"),
            "{msg}"
        );
    }

    #[test]
    fn draws_distinct_questions_from_each_section() {
        let bank = [section("a", "a", 10), section("b", "b", 5)].concat();
        let e = exam(bank, vec![draw_req("a", 4), draw_req("b", 3)], 1, None);

        let out = draw(&e, None, &none(), &[], 7).unwrap();
        assert_eq!(out.draws[0].len(), 4);
        assert_eq!(out.draws[1].len(), 3);
        assert!(out.draws[0].iter().all(|id| id.starts_with('a')));
        assert!(out.draws[1].iter().all(|id| id.starts_with('b')));
        assert_eq!(set(&out.draws[0]).len(), 4);
        assert_eq!(out.fresh, ["<a>", "<b>"]);
        assert_eq!(out.expected, None);

        // The same seed draws the same questions.
        assert_eq!(draw(&e, None, &none(), &[], 7).unwrap().draws, out.draws);
    }

    #[test]
    fn picks_stay_in_order_and_are_not_drawn_again() {
        let e = exam(
            section("a", "a", 10),
            vec![pick_req(&["a3", "a1"]), draw_req("a", 8)],
            1,
            None,
        );

        let out = draw(&e, None, &none(), &[], 1).unwrap();
        assert_eq!(out.draws[0], ["a3", "a1"]);
        assert!(!out.draws[1].iter().any(|id| id == "a1" || id == "a3"));
    }

    #[test]
    fn bad_picks_and_sections_are_named() {
        let e = exam(section("a", "a", 3), vec![pick_req(&["zz"])], 1, None);
        assert_eq!(
            err(draw(&e, None, &none(), &[], 1)),
            "there's no question <zz> in the bank (#pick(<zz>))"
        );

        let e = exam(
            section("a", "a", 3),
            vec![pick_req(&["a1"]), pick_req(&["a1"])],
            1,
            None,
        );
        assert_eq!(
            err(draw(&e, None, &none(), &[], 1)),
            "<a1> is picked twice in this exam"
        );

        let e = exam(section("a", "a", 3), vec![draw_req("nope", 1)], 1, None);
        assert_eq!(
            err(draw(&e, None, &none(), &[], 1)),
            "there's no section <nope> in the bank.\nLabel a heading in the bank:  = Title <nope>"
        );
    }

    #[test]
    fn never_draws_questions_used_this_term() {
        let e = exam(section("a", "a", 10), vec![draw_req("a", 4)], 1, None);
        let term: HashMap<String, String> = (1..=6)
            .map(|k| (format!("a{k}"), "final".to_string()))
            .collect();

        for seed in 0..20 {
            let out = draw(&e, None, &term, &[], seed).unwrap();
            assert_eq!(set(&out.draws[0]), HashSet::from(["a7", "a8", "a9", "a10"]));
        }
    }

    #[test]
    fn too_few_unused_questions_says_why() {
        let e = exam(
            section("a", "a", 10),
            vec![pick_req(&["a8"]), draw_req("a", 3)],
            1,
            None,
        );
        let term: HashMap<String, String> = (1..=7)
            .map(|k| (format!("a{k}"), "final".to_string()))
            .collect();

        assert_eq!(
            err(draw(&e, None, &term, &[], 1)),
            "<a> has 2 unused questions (7 are in final, 1 are elsewhere in this exam); #draw(<a>, 3) asks for 3.\n\
             Write 1 more, or draw fewer."
        );
    }

    #[test]
    fn too_few_counts_what_the_draw_already_holds() {
        let e = exam(section("a", "a", 3), vec![draw_req("a", 2)], 1, None);
        let old = build(&e, None, 1);

        let grown = exam(section("a", "a", 3), vec![draw_req("a", 5)], 1, None);
        assert_eq!(
            err(draw(&grown, Some(&old), &none(), &[], 1)),
            "<a> has 3 unused questions; #draw(<a>, 5) asks for 5.\n\
             Write 2 more, or draw fewer."
        );
    }

    #[test]
    fn minimums_by_kind() {
        let mut bank = section("a", "a", 10);
        bank[0].kind = Some("compute".into());
        bank[1].kind = Some("compute".into());

        let e = exam(
            bank.clone(),
            vec![draw_min("a", 3, json!({"compute": 2}))],
            1,
            None,
        );
        for seed in 0..20 {
            let out = draw(&e, None, &none(), &[], seed).unwrap();
            assert_eq!(out.draws[0].len(), 3);
            assert!(
                out.draws[0].contains(&"a1".to_string())
                    && out.draws[0].contains(&"a2".to_string())
            );
        }

        let e = exam(
            bank.clone(),
            vec![draw_min("a", 3, json!({"proof": 1}))],
            1,
            None,
        );
        assert_eq!(
            err(draw(&e, None, &none(), &[], 1)),
            "no question in <a> has kind \"proof\"; its kinds are compute."
        );

        let e = exam(
            bank.clone(),
            vec![draw_min("a", 3, json!({"compute": 3}))],
            1,
            None,
        );
        assert_eq!(
            err(draw(&e, None, &none(), &[], 1)),
            "<a> has 2 unused questions of kind \"compute\"; #draw(<a>, 3) asks for at least 3."
        );

        let e = exam(bank, vec![draw_min("a", 1, json!({"compute": 2}))], 1, None);
        assert_eq!(
            err(draw(&e, None, &none(), &[], 1)),
            "#draw(<a>, 1) asks for more minimum questions than 1 in total"
        );
    }

    #[test]
    fn rebuild_keeps_the_draw() {
        let bank = [section("a", "a", 10), section("b", "b", 5)].concat();
        let e = exam(
            bank.clone(),
            vec![draw_req("a", 4), draw_req("b", 2)],
            1,
            None,
        );

        let old = build(&e, None, 3);
        let out = draw(&e, Some(&old), &none(), &[], 99).unwrap();
        assert_eq!(out.draws, old.draws);
        assert!(out.fresh.is_empty());

        // Moving a #draw keeps its questions.
        let moved = exam(bank, vec![draw_req("b", 2), draw_req("a", 4)], 1, None);
        let out = draw(&moved, Some(&old), &none(), &[], 99).unwrap();
        assert_eq!(out.draws, [old.draws[1].clone(), old.draws[0].clone()]);
        assert!(out.fresh.is_empty());
    }

    #[test]
    fn deleted_question_is_replaced_and_the_rest_kept() {
        let e = exam(section("a", "a", 10), vec![draw_req("a", 4)], 1, None);
        let old = build(&e, None, 3);

        let gone = old.draws[0][1].clone();
        let mut e = e;
        e.bank.remove(&gone);

        let out = draw(&e, Some(&old), &none(), &[], 3).unwrap();
        assert_eq!(out.fresh, ["<a> (1 new)"]);
        let kept: Vec<&String> = old.draws[0].iter().filter(|id| **id != gone).collect();
        assert_eq!(out.draws[0].iter().take(3).collect::<Vec<_>>(), kept);
        assert!(!out.draws[0].contains(&gone));
        assert_eq!(set(&out.draws[0]).len(), 4);
    }

    #[test]
    fn resized_draw_keeps_what_fits() {
        let bank = section("a", "a", 10);
        let old = build(
            &exam(bank.clone(), vec![draw_req("a", 4)], 1, None),
            None,
            3,
        );

        let bigger = exam(bank.clone(), vec![draw_req("a", 6)], 1, None);
        let out = draw(&bigger, Some(&old), &none(), &[], 3).unwrap();
        assert_eq!(out.fresh, ["<a> (2 new)"]);
        assert_eq!(out.draws[0][..4], old.draws[0][..]);
        assert_eq!(set(&out.draws[0]).len(), 6);

        let smaller = exam(bank, vec![draw_req("a", 2)], 1, None);
        let out = draw(&smaller, Some(&old), &none(), &[], 3).unwrap();
        assert_eq!(out.fresh, ["<a> (kept 2)"]);
        assert_eq!(out.draws[0][..], old.draws[0][..2]);
    }

    #[test]
    fn renamed_section_keeps_the_draw() {
        let old = build(
            &exam(section("a", "a", 10), vec![draw_req("a", 4)], 1, None),
            None,
            3,
        );

        let renamed = exam(section("a", "b", 10), vec![draw_req("b", 4)], 1, None);
        let out = draw(&renamed, Some(&old), &none(), &[], 99).unwrap();
        assert_eq!(out.draws, old.draws);
        assert!(out.fresh.is_empty());

        // Not when some of the old questions are now elsewhere.
        let mut split = section("a", "b", 10);
        let moved = old.draws[0][0].clone();
        split.iter_mut().find(|q| q.id == moved).unwrap().section = Some("c".into());
        let e = exam(split, vec![draw_req("b", 4)], 1, None);
        assert_eq!(
            draw(&e, Some(&old), &none(), &[], 99).unwrap().fresh,
            ["<b>"]
        );

        // Nor when the count changed too.
        let bigger = exam(section("a", "b", 10), vec![draw_req("b", 5)], 1, None);
        assert_eq!(
            draw(&bigger, Some(&old), &none(), &[], 99).unwrap().fresh,
            ["<b>"]
        );
    }

    #[test]
    fn past_terms_are_avoided_when_the_bank_allows() {
        let e = exam(section("a", "a", 20), vec![draw_req("a", 5)], 1, None);
        let newest = past("W2026/final", &["a1", "a2", "a3", "a4", "a5"]);
        let older = past("W2025/final", &["a6", "a7", "a8", "a9", "a10"]);
        let all = [newest, older];

        for seed in 0..10 {
            let out = draw(&e, None, &none(), &all, seed).unwrap();
            assert!(
                out.draws[0]
                    .iter()
                    .all(|id| id[1..].parse::<usize>().unwrap() > 10),
                "{:?}",
                out.draws
            );
            assert_eq!(out.avoided, ["W2026/final", "W2025/final"]);
            assert_eq!(out.expected, Some(0.0));
            assert!(!out.over);
        }
    }

    #[test]
    fn past_terms_are_not_avoided_beyond_the_allowed_repeats() {
        let mut e = exam(section("a", "a", 20), vec![draw_req("a", 5)], 1, None);
        e.repeats = 1.0;

        let out = draw(&e, None, &none(), &[past("W2026/final", &["a1", "a2"])], 1).unwrap();
        assert!(out.avoided.is_empty());
        assert_eq!(out.expected, Some(0.5));
        assert!(!out.over);
    }

    #[test]
    fn forced_repeats_come_from_the_oldest_term() {
        let mut e = exam(section("a", "a", 6), vec![draw_req("a", 4)], 1, None);
        e.repeats = 0.0;

        let all = [
            past("W2026/final", &["a1", "a2"]),
            past("W2025/final", &["a3", "a4"]),
        ];

        for seed in 0..10 {
            let out = draw(&e, None, &none(), &all, seed).unwrap();
            assert_eq!(set(&out.draws[0]), HashSet::from(["a3", "a4", "a5", "a6"]));
            assert!(out.over);
            assert_eq!(out.expected, Some(2.0));
        }
    }

    #[test]
    fn past_exams_from_other_sections_are_not_named() {
        let bank = [section("a", "a", 10), section("b", "b", 4)].concat();
        let mut e = exam(bank, vec![draw_req("a", 3)], 1, None);
        e.repeats = 0.0;

        let out = draw(
            &e,
            None,
            &none(),
            &[past("W2026/quiz", &["b1"]), past("W2026/final", &["a1"])],
            1,
        )
        .unwrap();
        assert_eq!(out.avoided, ["W2026/final"]);
    }

    #[test]
    fn points_split_evenly() {
        let e = exam(section("a", "a", 4), vec![draw_req("a", 4)], 1, Some(8.0));
        let draws = vec![vec!["a1".into(), "a2".into(), "a3".into(), "a4".into()]];

        let (p, note) = points(&e, &draws, None).unwrap();
        assert!(p.values().all(|&x| x == 2.0) && p.len() == 4);
        assert_eq!(note, None);
    }

    #[test]
    fn points_split_unevenly_in_half_points() {
        let e = exam(section("a", "a", 3), vec![draw_req("a", 3)], 1, Some(7.0));
        let draws = vec![vec!["a1".into(), "a2".into(), "a3".into()]];

        let (p, note) = points(&e, &draws, None).unwrap();
        assert_eq!(p.values().copied().collect::<Vec<_>>(), [2.5, 2.5, 2.0]);
        assert_eq!(
            note.unwrap(),
            "7 points don't split evenly over 3 questions: 2 get 2.5, 1 gets 2"
        );
    }

    #[test]
    fn own_points_are_kept_and_the_rest_shared() {
        let mut bank = section("a", "a", 4);
        bank[0].points = Some(4.0);
        let e = exam(bank.clone(), vec![draw_req("a", 4)], 1, Some(10.0));
        let draws = vec![vec!["a1".into(), "a2".into(), "a3".into(), "a4".into()]];

        let (p, _) = points(&e, &draws, None).unwrap();
        assert_eq!(p["a1"], 4.0);
        assert_eq!(p["a2"] + p["a3"] + p["a4"], 6.0);

        // Without an exam total, only questions with their own points have any.
        let e = exam(bank.clone(), vec![draw_req("a", 4)], 1, None);
        assert_eq!(points(&e, &draws, None).unwrap().0.len(), 1);

        bank[1].points = Some(8.5);
        let e = exam(bank, vec![draw_req("a", 4)], 1, Some(10.0));
        assert_eq!(
            err(points(&e, &draws, None)),
            "questions with their own points already add up to 12.5, more than the exam's 10"
        );
    }

    #[test]
    fn own_points_below_the_total_are_an_error() {
        let mut bank = section("a", "a", 2);
        bank[0].points = Some(10.0);
        bank[1].points = Some(5.0);
        let e = exam(bank, vec![pick_req(&["a1", "a2"])], 1, Some(100.0));
        let draws = vec![vec!["a1".into(), "a2".into()]];

        assert_eq!(
            err(points(&e, &draws, None)),
            "every question has its own points, and they add up to 15, not the exam's 100.\nChange points: to 15, or leave it out."
        );

        // Matching the total is fine.
        let mut e = e;
        e.points = Some(15.0);
        assert_eq!(points(&e, &draws, None).unwrap().0.len(), 2);
    }

    #[test]
    fn replacement_takes_the_points_it_replaces() {
        let e = exam(section("a", "a", 4), vec![draw_req("a", 3)], 1, Some(7.0));
        let old = Entry {
            points: BTreeMap::from([("a1".into(), 2.0), ("a2".into(), 2.5), ("a3".into(), 2.5)]),
            ..Entry::default()
        };

        // a2 (2.5) left; a4 takes its 2.5, a1 keeps 2.
        let draws = vec![vec!["a1".into(), "a3".into(), "a4".into()]];
        let (p, _) = points(&e, &draws, Some(&old)).unwrap();
        assert_eq!((p["a1"], p["a3"], p["a4"]), (2.0, 2.5, 2.5));
    }

    #[test]
    fn letters_are_balanced_without_long_runs() {
        for max_run in 1..=3 {
            for seed in 0..20 {
                let bag = letters(&[4; 20], max_run, &mut rng(seed, 0));
                for l in 0..4 {
                    assert_eq!(bag.iter().filter(|&&x| x == l).count(), 5);
                }
                assert!(
                    bag.chunk_by(|a, b| a == b).all(|run| run.len() <= max_run),
                    "{bag:?}"
                );
            }
        }
    }

    #[test]
    fn letters_fit_each_question() {
        let sizes = [2, 4, 3, 4, 2, 5, 4, 3, 2, 5];
        for seed in 0..20 {
            let bag = letters(&sizes, 3, &mut rng(seed, 0));
            assert!(bag.iter().zip(sizes).all(|(&l, n)| l < n), "{bag:?}");
        }

        assert!(letters(&[], 3, &mut rng(0, 0)).is_empty());
    }

    #[test]
    fn perm_puts_the_answer_at_the_letter() {
        let q = question("q", "a", 5, &[3]);
        for letter in 0..5 {
            let p = perm_for(&q, Some(letter), &mut rng(1, 0));
            assert_eq!(p[letter], 3);
            assert_eq!(p.iter().copied().collect::<HashSet<_>>().len(), 5);
        }

        let mut fixed = q.clone();
        fixed.shuffle = false;
        assert_eq!(perm_for(&fixed, Some(1), &mut rng(1, 0)), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn versions_shuffle_draws_but_not_picks() {
        let e = exam(
            section("a", "a", 12),
            vec![pick_req(&["a3", "a1"]), draw_req("a", 8)],
            4,
            None,
        );

        let entry = build(&e, None, 11);
        assert_eq!(entry.versions.len(), 4);

        let mut orders = HashSet::new();
        for blocks in entry.versions.values() {
            assert_eq!(
                blocks[0].iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
                ["a3", "a1"]
            );

            let drawn: Vec<String> = blocks[1].iter().map(|p| p.id.clone()).collect();
            assert_eq!(set(&drawn), set(&entry.draws[1]));
            for p in blocks.iter().flatten() {
                let mut sorted = p.perm.clone();
                sorted.sort();
                assert_eq!(sorted, [0, 1, 2, 3]);
            }
            orders.insert(drawn);
        }

        assert!(orders.len() > 1, "versions should differ in order");
    }

    #[test]
    fn each_version_balances_its_answer_letters() {
        let e = exam(section("a", "a", 20), vec![draw_req("a", 20)], 3, None);
        let entry = build(&e, None, 5);
        for v in ["A", "B", "C"] {
            let key = key_of(&entry, v);
            for l in ["A", "B", "C", "D"] {
                assert_eq!(key.iter().filter(|k| *k == l).count(), 5, "{v}: {key:?}");
            }
            assert!(
                key.chunk_by(|a, b| a == b).all(|run| run.len() <= 3),
                "{key:?}"
            );
        }
    }

    #[test]
    fn written_and_multi_answer_questions_are_left_out_of_the_balance() {
        let bank = vec![
            question("w", "a", 0, &[]),
            question("m", "a", 4, &[0, 2]),
            question("s", "a", 2, &[1]),
        ];

        let e = exam(bank, vec![pick_req(&["w", "m", "s"])], 1, None);
        let entry = build(&e, None, 5);
        let key = key_of(&entry, "A");

        assert_eq!(key[0], "");
        assert_eq!(key[1].len(), 2);
        assert_eq!(key[2].len(), 1);
    }

    #[test]
    fn rebuild_keeps_every_version_even_with_another_seed() {
        let e = exam(section("a", "a", 10), vec![draw_req("a", 6)], 3, None);
        let old = build(&e, None, 1);

        let (v, edits) = versions(&e, &old.draws, 2, Some(&old));
        assert_eq!(
            serde_json::to_value(&v).unwrap(),
            serde_json::to_value(&old.versions).unwrap()
        );
        assert_eq!(edits, Edits::default());
    }

    #[test]
    fn replacement_takes_the_slot_and_letter() {
        let e = exam(section("a", "a", 10), vec![draw_req("a", 4)], 3, Some(9.0));
        let old = build(&e, None, 4);

        // A question with the larger share of points leaves.
        let gone = old.draws[0]
            .iter()
            .find(|id| old.points[*id] == 2.5)
            .unwrap()
            .clone();
        let mut e = e;
        e.bank.remove(&gone);

        let new = build(&e, Some(&old), 4);
        let added: Vec<&String> = new.draws[0]
            .iter()
            .filter(|id| !old.draws[0].contains(id))
            .collect();
        assert_eq!(added.len(), 1);
        let added = added[0];
        assert_eq!(new.points[added], 2.5);

        for v in ["A", "B", "C"] {
            let slot = old.versions[v][0]
                .iter()
                .position(|p| p.id == gone)
                .unwrap();
            assert_eq!(&new.versions[v][0][slot].id, added);
            assert_eq!(key_of(&new, v)[slot], key_of(&old, v)[slot]);

            for (k, p) in new.versions[v][0]
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != slot)
            {
                assert_eq!(p.id, old.versions[v][0][k].id);
                assert_eq!(p.perm, old.versions[v][0][k].perm);
            }
        }
    }

    /// `q`'s choices in printed order in version A, by their words.
    fn printed(e: &Exam, entry: &Entry, id: &str) -> Vec<String> {
        let p = entry.versions["A"]
            .iter()
            .flatten()
            .find(|p| p.id == id)
            .unwrap();
        p.perm
            .iter()
            .map(|&j| e.bank[id].plains[j].clone())
            .collect()
    }

    fn edited(e: &Exam, id: &str, edit: impl FnOnce(&mut Question)) -> Exam {
        let mut q = e.bank[id].clone();
        edit(&mut q);
        let mut e = exam(
            e.bank.values().cloned().collect(),
            e.raw_requests.clone(),
            e.versions,
            e.points,
        );
        e.bank.insert(id.into(), q);
        e
    }

    #[test]
    fn reworded_choice_keeps_its_place() {
        let e = exam(
            vec![question("q", "a", 4, &[1])],
            vec![pick_req(&["q"])],
            1,
            None,
        );
        let old = build(&e, None, 8);

        let e2 = edited(&e, "q", |q| {
            q.plains[2] = "q choice charlie reworded".into();
            q.texts[2] = "[q choice charlie reworded]".into();
        });

        let (v, edits) = versions(&e2, &old.draws, 8, Some(&old));
        assert_eq!(v["A"][0][0].perm, old.versions["A"][0][0].perm);
        assert_eq!(
            edits,
            Edits {
                changed: vec!["q".into()],
                moved: vec![]
            }
        );
    }

    #[test]
    fn rewritten_choice_moves_to_the_end_and_says_so() {
        let e = exam(
            vec![question("q", "a", 4, &[1])],
            vec![pick_req(&["q"])],
            1,
            None,
        );
        let old = build(&e, None, 8);
        let before = printed(&e, &old, "q");

        let e2 = edited(&e, "q", |q| {
            q.plains[3] = "something entirely unrelated here".into();
            q.texts[3] = "[something entirely unrelated here]".into();
        });

        let (v, edits) = versions(&e2, &old.draws, 8, Some(&old));
        assert_eq!(
            edits,
            Edits {
                changed: vec!["q".into()],
                moved: vec!["q".into()]
            }
        );

        let now: Vec<&String> = v["A"][0][0]
            .perm
            .iter()
            .map(|&j| &e2.bank["q"].plains[j])
            .collect();
        let mut want: Vec<&String> = before.iter().filter(|t| !t.contains("delta")).collect();
        want.push(&e2.bank["q"].plains[3]);
        assert_eq!(now, want);
    }

    #[test]
    fn removed_choice_closes_the_gap_and_new_ones_go_last() {
        let e = exam(
            vec![question("q", "a", 4, &[1])],
            vec![pick_req(&["q"])],
            1,
            None,
        );
        let old = build(&e, None, 8);
        let before = printed(&e, &old, "q");

        // Drop "delta" (index 3).
        let e2 = edited(&e, "q", |q| {
            q.choices = 3;
            q.plains.pop();
            q.texts.pop();
        });

        let new = build(&e2, Some(&old), 8);
        assert!(versions(&e2, &old.draws, 8, Some(&old)).1.moved.is_empty());
        let expect: Vec<String> = before
            .iter()
            .filter(|t| !t.contains("delta"))
            .cloned()
            .collect();
        assert_eq!(printed(&e2, &new, "q"), expect);

        // Add "echo".
        let e3 = edited(&e, "q", |q| {
            q.choices = 5;
            q.plains.push("q choice echo".into());
            q.texts.push("[q choice echo]".into());
        });

        let new = build(&e3, Some(&old), 8);
        assert!(versions(&e3, &old.draws, 8, Some(&old)).1.moved.is_empty());
        let mut expect = before.clone();
        expect.push("q choice echo".into());
        assert_eq!(printed(&e3, &new, "q"), expect);
    }

    #[test]
    fn moved_answer_keeps_the_order_and_changes_the_key() {
        let e = exam(
            vec![question("q", "a", 4, &[1])],
            vec![pick_req(&["q"])],
            1,
            None,
        );
        let old = build(&e, None, 8);

        let e2 = edited(&e, "q", |q| q.correct = vec![2]);
        let new = build(&e2, Some(&old), 8);
        assert_eq!(printed(&e2, &new, "q"), printed(&e, &old, "q"));

        let pos = |entry: &Entry, j: usize| {
            entry.versions["A"][0][0]
                .perm
                .iter()
                .position(|&x| x == j)
                .unwrap()
        };
        assert_eq!(
            key_of(&new, "A")[0],
            ((b'A' + pos(&new, 2) as u8) as char).to_string()
        );
        assert_ne!(key_of(&new, "A"), key_of(&old, "A"));
    }

    #[test]
    fn unshuffled_question_shows_choices_in_bank_order() {
        let mut q = question("q", "a", 4, &[1]);
        q.shuffle = false;

        let e = exam(vec![q], vec![pick_req(&["q"])], 2, None);
        let old = build(&e, None, 8);
        assert!(old.versions.values().all(|b| b[0][0].perm == [0, 1, 2, 3]));

        let e2 = edited(&e, "q", |q| q.correct = vec![3]);
        let (v, edits) = versions(&e2, &old.draws, 8, Some(&old));
        assert_eq!(v["A"][0][0].perm, [0, 1, 2, 3]);
        assert_eq!(
            edits,
            Edits {
                changed: vec!["q".into()],
                moved: vec![]
            }
        );
    }

    #[test]
    fn rewording_tells_close_from_new_text() {
        let a = Shape::of(&question("q", "a", 2, &[0]));
        let mut q = question("q", "a", 2, &[0]);
        q.plains[0] = "q choice alpha slightly".into();
        assert!(a.reworded(&Shape::of(&q), 0));
        q.plains[0] = "something entirely unrelated here".into();
        assert!(!a.reworded(&Shape::of(&q), 0));

        assert!(a.same(&Shape::of(&question("q", "a", 2, &[0]))));
        assert!(!a.same(&Shape::of(&question("q", "a", 2, &[1]))));
    }

    #[test]
    fn numbers_print_like_people_write_them() {
        assert_eq!(fmt_points(0.07 * 100.0), "7");
        assert_eq!(fmt_points(2.5), "2.5");
        assert_eq!(fmt_points(20.0), "20");

        assert_eq!(plural(1, "question"), "question");
        assert_eq!(plural(2, "question"), "questions");
    }
}
