use std::{
    fmt,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// What tells two versions of a file apart. Two kinds are in use:
///
/// - What the server calls its version, such as an ETag. A server can refuse to replace anything else.
/// - Size and time, for servers that have nothing better. It starts with `~`, and is only good for a look.
///
/// A second line may follow that only depends on the content, for servers whose own mark changes more often than that.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Mark(String);

impl Mark {
    /// Servers write the same mark with and without quotes, depending on the question.
    pub(crate) fn server(text: &str) -> Option<Self> {
        let (weak, text) = text.strip_prefix("W/").map_or(("", text), |rest| ("W/", rest));
        let text = text.trim_matches('"');
        (!text.is_empty()).then(|| Self(format!("{weak}{text}")))
    }

    pub(crate) fn with_content(self, content: &str) -> Self {
        Self(format!("{}\n{content}", self.0))
    }

    /// What only depends on the content, if the server says enough for that.
    pub(crate) fn content(&self) -> Option<&str> {
        self.0.split_once('\n').map(|(_, content)| content)
    }

    /// What the server itself knows.
    fn own(&self) -> &str {
        self.0.split_once('\n').map_or(&self.0, |(own, _)| own)
    }

    pub(crate) fn time(size: u64, modified: Option<SystemTime>) -> Self {
        let time = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map_or(0, |time| time.as_secs());
        Self(format!("~{size}-{time}"))
    }

    /// For servers that only know the day in a listing. See [`Mark::same`].
    pub(crate) fn digits(size: u64, digits: &str) -> Self {
        Self(format!("~{size}-{digits}"))
    }

    /// Whether the server itself can compare this mark. A weak one says "about the same", which is not enough.
    pub(crate) fn strong(&self) -> bool {
        !self.0.starts_with("W/") && !self.0.starts_with('~')
    }

    pub(crate) fn quoted(&self) -> String {
        format!("\"{}\"", self.own())
    }

    /// The mark without the word "weak". Apache takes that word away a second after a change, and nothing else of it.
    pub(crate) fn bare(&self) -> &str {
        self.own().strip_prefix("W/").unwrap_or(self.own())
    }

    /// Whether both are the same version, as far as one can tell. One may say the day and the other the second.
    pub fn same(&self, other: &Self) -> bool {
        let day = |short: &str, long: &str| short.starts_with('~') && short.contains('-') && long.starts_with(short);
        self.bare() == other.bare()
            || (self.content().is_some() && self.content() == other.content())
            || (self.0.len() == other.0.len() + 6 && day(&other.0, &self.0))
            || (other.0.len() == self.0.len() + 6 && day(&self.0, &other.0))
    }

    /// Whether this one should take the place of the other, because it is the same version and the server knows it under
    /// this mark now.
    pub fn renews(&self, old: &Self) -> bool {
        self.content().is_some() && self != old && self.same(old)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for Mark {
    fn from(text: String) -> Self {
        Self(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_make_no_difference() {
        assert_eq!(Mark::server("\"abc\""), Mark::server("abc"));
        assert_ne!(Mark::server("W/\"abc\""), Mark::server("abc"));
        assert_eq!(Mark::server("\"\""), None);
        assert!(Mark::server("\"abc\"").unwrap().strong());
        assert!(!Mark::server("W/\"abc\"").unwrap().strong());
        assert!(Mark::server("W/\"abc\"").unwrap().same(&Mark::server("abc").unwrap()));
        assert!(!Mark::server("W/\"abc\"").unwrap().same(&Mark::server("W/\"abd\"").unwrap()));
        assert!(!Mark::time(3, None).strong());
    }

    #[test]
    fn a_weak_mark_becomes_a_strong_one_by_itself() {
        let (weak, strong) = (Mark::server("W/\"abc\"").unwrap(), Mark::server("\"abc\"").unwrap());
        assert!(weak.same(&strong) && strong.same(&weak));
        assert!(!weak.same(&Mark::server("\"abd\"").unwrap()));
    }

    #[test]
    fn a_day_and_a_second_can_be_the_same() {
        let (day, second) = (Mark::digits(5, "20270101"), Mark::digits(5, "20270101093000"));
        assert!(day.same(&second) && second.same(&day));
        assert!(!day.same(&Mark::digits(5, "20270102093000")));
        assert!(!day.same(&Mark::digits(6, "20270101093000")));
        // Two exact times are compared exactly.
        assert!(!second.same(&Mark::digits(5, "20270101093001")));
    }
}
