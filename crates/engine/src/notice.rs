//! What a person should hear about while nobody looks at the window.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use crate::{Language, Location, Overview};

/// A problem that comes back within this time is still the same one.
const REMEMBER: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub text: String,
}

/// Knows what has been said, so that nobody hears the same thing twice.
#[derive(Default)]
pub struct Notices {
    /// Location and subject, and when it was there for the last time. Nothing before the first look.
    known: Option<BTreeMap<(String, Subject), Instant>>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Subject {
    Problem(String),
    Conflict(u64),
    Refused(String),
    Shared(String),
    Deletions,
}

impl Notices {
    /// What is new since the last look. The first look only remembers: what has been waiting since yesterday is in the
    /// window already.
    pub fn look(&mut self, overview: &Overview, language: Language) -> Vec<Notice> {
        self.look_at(overview, language, Instant::now())
    }

    fn look_at(&mut self, overview: &Overview, language: Language, now: Instant) -> Vec<Notice> {
        let first = self.known.is_none();
        let known = self.known.get_or_insert_default();
        known.retain(|_, seen| now.duration_since(*seen) < REMEMBER);
        let mut notices = Vec::new();
        for location in overview.locations.iter().filter(|location| !location.paused) {
            let mut new = |subject| known.insert((location.id.clone(), subject), now).is_none();
            notices.extend(about(location, language, &mut new));
        }
        if first { Vec::new() } else { notices }
    }
}

/// At most one of each kind, however many files there are.
fn about(location: &Location, language: Language, new: &mut impl FnMut(Subject) -> bool) -> Vec<Notice> {
    let name = &location.name;
    let mut notices = Vec::new();
    let mut add = |title: String, text: String| notices.push(Notice { title, text });
    let say = |english: &str, parts: &[&str]| language.say(english, parts);
    if let Some(problem) = &location.problem
        && new(Subject::Problem(problem.code.clone()))
    {
        add(say("{} needs you", &[name]), language.translate(&problem.message));
    }
    let conflicts: Vec<_> = location.conflicts.iter().filter(|found| new(Subject::Conflict(found.id))).collect();
    match conflicts[..] {
        [] => {}
        [one] => add(
            say("{} was changed in two places", &[last(&one.other)]),
            say("Both versions are in {}. Open Mountli to choose.", &[name]),
        ),
        _ => add(
            say("{} files were changed in two places", &[&conflicts.len().to_string()]),
            say("All versions are in {}. Open Mountli to choose.", &[name]),
        ),
    }
    let refused: Vec<_> = location.refused.iter().filter(|found| new(Subject::Refused(found.name.clone()))).collect();
    match refused[..] {
        [] => {}
        [one] => add(say("{} does not take {}", &[name, last(&one.name)]), language.translate(&one.reason)),
        _ => add(
            say("{} does not take {} files", &[name, &refused.len().to_string()]),
            say("They are safe on this device. Open Mountli to see why.", &[]),
        ),
    }
    for found in location.shared.iter().filter(|found| new(Subject::Shared(found.name.clone()))).take(1) {
        let who = if found.who.is_empty() { say("Somebody else", &[]) } else { found.who.clone() };
        add(
            say("{} has {} open as well", &[&who, last(&found.name)]),
            say("If both of you save it, both versions stay.", &[]),
        );
    }
    if location.deletions > 0 && new(Subject::Deletions) {
        add(
            say("Delete {} files in {}?", &[&location.deletions.to_string(), name]),
            say("They are still on the server. Open Mountli to decide.", &[]),
        );
    }
    notices
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Conflict, Engine, Problem, Refused};

    fn overview() -> Overview {
        let mut overview = Engine::with_examples().unwrap().overview().unwrap();
        overview.locations.truncate(1);
        let location = &mut overview.locations[0];
        location.name = "Work".to_owned();
        (location.paused, location.problem, location.deletions) = (false, None, 0);
        (location.conflicts, location.refused) = (Vec::new(), Vec::new());
        overview
    }

    fn conflict(id: u64, name: &str) -> Conflict {
        Conflict { id, mine: format!("/Notes/{name} (mine)"), other: format!("/Notes/{name}"), at: 0 }
    }

    fn titles(notices: Vec<Notice>) -> Vec<String> {
        notices.into_iter().map(|notice| notice.title).collect()
    }

    #[test]
    fn everybody_hears_about_something_once() {
        let (mut notices, mut overview, start) = (Notices::default(), overview(), Instant::now());
        overview.locations[0].conflicts = vec![conflict(1, "Old.txt")];
        assert_eq!(notices.look_at(&overview, Language::English, start), [], "it has been there since yesterday");
        overview.locations[0].conflicts.push(conflict(2, "Plan.txt"));
        assert_eq!(
            titles(notices.look_at(&overview, Language::English, start)),
            ["Plan.txt was changed in two places"]
        );
        assert_eq!(notices.look_at(&overview, Language::English, start), []);
        overview.locations[0].conflicts = (2..6).map(|id| conflict(id, "Plan.txt")).collect();
        assert_eq!(
            titles(notices.look_at(&overview, Language::English, start)),
            ["3 files were changed in two places"]
        );
    }

    #[test]
    fn a_problem_that_comes_and_goes_is_said_once_an_hour() {
        let (mut notices, mut overview, start) = (Notices::default(), overview(), Instant::now());
        notices.look_at(&overview, Language::English, start);
        let refused = Refused { name: "/Film.mov".to_owned(), reason: "The server is full.".to_owned() };
        overview.locations[0].refused = vec![refused.clone()];
        let found = notices.look_at(&overview, Language::English, start);
        assert_eq!(
            (found[0].title.as_str(), found[0].text.as_str()),
            ("Work does not take Film.mov", "The server is full.")
        );
        overview.locations[0].refused.clear();
        assert_eq!(notices.look_at(&overview, Language::English, start + REMEMBER / 2), []);
        overview.locations[0].refused = vec![refused];
        assert_eq!(notices.look_at(&overview, Language::English, start + REMEMBER / 2), []);
        assert_eq!(
            titles(notices.look_at(&overview, Language::English, start + REMEMBER * 2)),
            ["Work does not take Film.mov"]
        );
    }

    #[test]
    fn what_needs_a_person_is_said_and_a_pause_is_quiet() {
        let (mut notices, mut overview, start) = (Notices::default(), overview(), Instant::now());
        notices.look_at(&overview, Language::English, start);
        let problem = Problem { code: "login".to_owned(), message: "The password is wrong.".to_owned(), detail: None };
        let location = &mut overview.locations[0];
        (location.problem, location.deletions, location.paused) = (Some(problem), 400, true);
        assert_eq!(notices.look_at(&overview, Language::English, start), []);
        overview.locations[0].paused = false;
        assert_eq!(
            titles(notices.look_at(&overview, Language::English, start)),
            ["Work needs you", "Delete 400 files in Work?"]
        );
        // No network is no news: it says so in the window, and everything goes on by itself.
        overview.locations[0].unreachable_since = Some(1);
        assert_eq!(notices.look_at(&overview, Language::English, start), []);
    }

    #[test]
    fn a_document_that_others_have_open_is_named() {
        let (mut notices, mut overview, start) = (Notices::default(), overview(), Instant::now());
        notices.look_at(&overview, Language::English, start);
        let shared = crate::Shared { name: "/Offers/Plan.docx".to_owned(), who: "Anna".to_owned() };
        overview.locations[0].shared = vec![shared];
        assert_eq!(titles(notices.look_at(&overview, Language::English, start)), ["Anna has Plan.docx open as well"]);
        let german = Notices { known: Some(BTreeMap::new()) }.look_at(&overview, Language::German, start);
        assert_eq!(titles(german), ["Anna hat Plan.docx auch offen"]);
        assert_eq!(notices.look_at(&overview, Language::English, start), []);
    }
}
