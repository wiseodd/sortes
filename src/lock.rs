//! `sortes.lock`: one per folder, one entry per exam. An entry records which
//! questions the exam drew, their points, and each version's question and
//! choice order. Typst reads it to render; `sortes build` reads every lock to
//! know which questions are used.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::draw::Shape;

pub const FORMAT: u32 = 2;

/// Version name -> per request -> questions in display order.
pub type Versions = BTreeMap<String, Vec<Vec<Placed>>>;
/// Version name -> answer letters per question, in printed order.
pub type Key = BTreeMap<String, Vec<String>>;
pub const FILE: &str = "sortes.lock";

#[derive(Serialize, Deserialize, Clone)]
pub struct Lock {
    pub sortes: u32,
    #[serde(default)]
    pub exams: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Entry {
    /// The day of the exam (YYYY-MM-DD), from its `date:`. Once it has
    /// passed, the exam is a record of what students were given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// When the exam was first drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    /// The exam's draw/pick requests, as they were when drawn.
    #[serde(default)]
    pub requests: Vec<serde_json::Value>,
    /// Question IDs per request, in request order.
    #[serde(default)]
    pub draws: Vec<Vec<String>>,
    #[serde(default)]
    pub points: BTreeMap<String, f64>,
    /// Version name -> per request -> questions in display order.
    #[serde(default)]
    pub versions: Versions,
    /// Each drawn question's choice count and answers when it was placed, to
    /// notice edits.
    #[serde(default)]
    pub shapes: BTreeMap<String, Shape>,
    /// Version name -> answer letters per question, as last reported.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key: Key,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Placed {
    pub id: String,
    /// `perm[i]` is the original index of the choice shown at position i.
    pub perm: Vec<usize>,
    /// For a given exam whose question was fixed since: the choice printed at
    /// position i as an index into today's question, or none if it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<Vec<Option<usize>>>,
}

impl Entry {
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.draws.iter().flatten()
    }

    /// The exam's day, or when it was drawn if the file gives no date.
    pub fn when(&self) -> Option<&String> {
        self.date.as_ref().or(self.drawn.as_ref())
    }

    /// True once the exam's `date:` has passed.
    pub fn given(&self) -> bool {
        self.date
            .as_ref()
            .is_some_and(|d| d.as_str() < today().as_str())
    }

    /// Answer letters per question in each version, from the choice orders.
    pub fn letters(&self) -> Key {
        self.versions
            .iter()
            .map(|(v, blocks)| {
                let keys = blocks
                    .iter()
                    .flatten()
                    .map(|p| match self.shapes.get(&p.id) {
                        Some(s) => p
                            .perm
                            .iter()
                            .enumerate()
                            .filter(|(_, j)| s.correct.contains(j))
                            .map(|(i, _)| (b'A' + i as u8) as char)
                            .collect(),
                        None => String::new(),
                    })
                    .collect();
                (v.clone(), keys)
            })
            .collect()
    }

    /// Points per question in each version, in printed order.
    pub fn points_in_order(&self) -> BTreeMap<String, Vec<Option<f64>>> {
        self.versions
            .iter()
            .map(|(v, blocks)| {
                (
                    v.clone(),
                    blocks
                        .iter()
                        .flatten()
                        .map(|p| self.points.get(&p.id).copied())
                        .collect(),
                )
            })
            .collect()
    }
}

impl Lock {
    pub fn empty() -> Self {
        Lock {
            sortes: FORMAT,
            exams: BTreeMap::new(),
        }
    }

    pub fn read(path: &Path) -> Result<Option<Lock>> {
        if !path.exists() {
            return Ok(None);
        }

        let text = std::fs::read_to_string(path)
            .with_context(|| format!("couldn't read {}", path.display()))?;
        let lock: Lock = serde_json::from_str(&text).with_context(|| {
            format!(
                "{} isn't a lock file this version of sortes can read",
                path.display()
            )
        })?;

        Ok(Some(lock))
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        std::fs::write(path, text).with_context(|| format!("couldn't write {}", path.display()))
    }
}

/// Today's date in the local time zone, as YYYY-MM-DD.
pub fn today() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{build, exam, pick_req, question};

    /// A temporary folder, removed when dropped.
    struct Scratch(std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("sortes-unit-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    #[test]
    #[cfg(unix)]
    fn today_is_the_local_date() {
        let out = std::process::Command::new("date")
            .arg("+%Y-%m-%d")
            .output()
            .unwrap();
        assert_eq!(today(), String::from_utf8(out.stdout).unwrap().trim());
    }

    #[test]
    fn given_once_the_date_has_passed() {
        let at = |d: Option<&str>| Entry {
            date: d.map(Into::into),
            ..Entry::default()
        };

        assert!(at(Some("2000-01-01")).given());
        assert!(!at(Some(&today())).given());
        assert!(!at(Some("2999-01-01")).given());
        assert!(!at(None).given());

        let e = Entry {
            date: None,
            drawn: Some("2026-01-01".into()),
            ..Entry::default()
        };
        assert_eq!(e.when().map(String::as_str), Some("2026-01-01"));
    }

    #[test]
    fn round_trip_keeps_every_field() {
        let e = exam(
            vec![question("q", "a", 4, &[1]), question("w", "a", 0, &[])],
            vec![pick_req(&["q", "w"])],
            2,
            Some(5.0),
        );

        let mut entry = build(&e, None, 42);
        entry.date = Some("2027-02-26".into());
        entry.versions.get_mut("A").unwrap()[0][0].paper =
            Some(vec![Some(1), None, Some(0), Some(2)]);

        let mut lock = Lock::empty();
        lock.exams.insert("midterm".into(), entry);

        let dir = scratch("round-trip");
        let path = dir.0.join(FILE);
        lock.write(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("}\n"));

        let back = Lock::read(&path).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&back).unwrap(),
            serde_json::to_value(&lock).unwrap()
        );

        // Writing again gives the same bytes.
        back.write(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn schema_is_stable() {
        let e = exam(
            vec![question("q", "a", 2, &[1])],
            vec![pick_req(&["q"])],
            1,
            Some(2.0),
        );

        let mut lock = Lock::empty();
        let mut entry = build(&e, None, 7);
        entry.drawn = Some("2027-01-01".into());
        entry.title = Some("Quiz".into());
        lock.exams.insert("quiz".into(), entry);

        let v = serde_json::to_value(&lock).unwrap();
        assert_eq!(v["sortes"], 2);

        let quiz = v["exams"]["quiz"].as_object().unwrap();
        let keys: Vec<&str> = quiz.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "drawn", "title", "seed", "requests", "draws", "points", "versions", "shapes",
                "key"
            ]
        );

        let placed = quiz["versions"]["A"][0][0].as_object().unwrap();
        assert_eq!(placed.keys().collect::<Vec<_>>(), ["id", "perm"]);

        let shape = quiz["shapes"]["q"].as_object().unwrap();
        assert_eq!(
            shape.keys().collect::<Vec<_>>(),
            ["choices", "correct", "stem", "texts", "choice_words"]
        );
    }

    #[test]
    fn reads_older_locks() {
        // Format 2 as first written: no shapes text, no key, no dates.
        let dir = scratch("older");
        let path = dir.0.join(FILE);
        std::fs::write(
            &path,
            r#"{"sortes": 2, "exams": {"midterm": {"seed": 1, "requests": [], "draws": [["q"]],
                "points": {"q": 2.0}, "versions": {"A": [[{"id": "q", "perm": [1, 0]}]]},
                "shapes": {"q": {"choices": 2, "correct": [0]}}}}}"#,
        )
        .unwrap();

        let lock = Lock::read(&path).unwrap().unwrap();
        let e = &lock.exams["midterm"];
        assert!(e.key.is_empty() && e.date.is_none());
        assert_eq!(e.letters()["A"], ["B"]);
        assert_eq!(e.points_in_order()["A"], [Some(2.0)]);
        assert!(Lock::read(&dir.0.join("missing.lock")).unwrap().is_none());
    }

    #[test]
    fn unreadable_lock_is_named() {
        let dir = scratch("bad");
        let path = dir.0.join(FILE);
        std::fs::write(&path, "{\"exams\": 3}").unwrap();

        let msg = format!("{:#}", Lock::read(&path).err().unwrap());
        assert!(
            msg.starts_with(&format!(
                "{} isn't a lock file this version of sortes can read",
                path.display()
            )),
            "{msg}"
        );

        let folder = dir.0.join("folder.lock");
        std::fs::create_dir_all(&folder).unwrap();
        let msg = format!("{:#}", Lock::read(&folder).err().unwrap());
        assert!(
            msg.starts_with(&format!("couldn't read {}", folder.display())),
            "{msg}"
        );
    }
}
