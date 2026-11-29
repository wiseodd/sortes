//! Builders for unit tests.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::draw::{self, Exam, Question, Shape};
use crate::lock::Entry;

/// A shuffled single- or multi-answer question whose choices read
/// "<id> choice alpha", "<id> choice bravo", ...
pub fn question(id: &str, section: &str, choices: usize, correct: &[usize]) -> Question {
    let plains: Vec<String> = (0..choices)
        .map(|k| format!("{id} choice {}", WORDS[k]))
        .collect();

    Question {
        id: id.into(),
        section: Some(section.into()),
        kind: None,
        choices,
        correct: correct.to_vec(),
        points: None,
        shuffle: true,
        stem: format!("[Stem of {id}]"),
        texts: plains.iter().map(|p| format!("[{p}]")).collect(),
        plains,
    }
}

const WORDS: [&str; 6] = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot"];

/// `n` four-choice questions `<prefix>1`, `<prefix>2`, ... in `section`.
pub fn section(prefix: &str, section: &str, n: usize) -> Vec<Question> {
    (1..=n)
        .map(|k| question(&format!("{prefix}{k}"), section, 4, &[k % 4]))
        .collect()
}

pub fn draw_req(section: &str, n: usize) -> Value {
    json!({"sortes-tag": "draw", "section": section, "n": n, "min": {}})
}

pub fn draw_min(section: &str, n: usize, min: Value) -> Value {
    json!({"sortes-tag": "draw", "section": section, "n": n, "min": min})
}

pub fn pick_req(ids: &[&str]) -> Value {
    json!({"sortes-tag": "pick", "ids": ids})
}

/// An exam over `bank` with these requests, as Typst would report it.
pub fn exam(
    bank: Vec<Question>,
    requests: Vec<Value>,
    versions: usize,
    points: Option<f64>,
) -> Exam {
    let mut items = vec![json!({
        "sortes-tag": "exam", "title": null, "versions": versions, "points": points, "seed": null,
        "max-run": 3, "repeats": 0.1, "date": null, "questions": [],
    })];
    items.extend(requests);

    let mut exam = Exam::from_metadata(items).unwrap();
    exam.bank = bank.into_iter().map(|q| (q.id.clone(), q)).collect();
    exam
}

/// The lock entry `sortes build` would write, with no other exams or terms.
pub fn build(exam: &Exam, old: Option<&Entry>, seed: u64) -> Entry {
    let outcome = draw::draw(exam, old, &HashMap::new(), &[], seed).unwrap();
    let (points, _) = draw::points(exam, &outcome.draws, old).unwrap();
    let (versions, _) = draw::versions(exam, &outcome.draws, seed, old);
    let shapes = outcome
        .draws
        .iter()
        .flatten()
        .map(|id| (id.clone(), Shape::of(&exam.bank[id])))
        .collect();

    let mut entry = Entry {
        seed: Some(seed),
        requests: exam.raw_requests.clone(),
        draws: outcome.draws,
        points,
        versions,
        shapes,
        ..Entry::default()
    };
    entry.key = entry.letters();
    entry
}
