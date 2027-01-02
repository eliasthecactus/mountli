//! The languages that Mountli speaks.
//!
//! Every sentence is written in English first. The files in `words/` say the same in another language, for this engine
//! and for the interface. What nobody has translated stays English.

use std::{collections::BTreeMap, sync::LazyLock};

use serde::{Deserialize, Serialize};

/// The English sentence, and what it is called in the other language. `{}` stands for anything.
type Words = BTreeMap<String, String>;

static GERMAN: LazyLock<Words> = LazyLock::new(|| words(include_str!("../../../words/de.json")));
static FRENCH: LazyLock<Words> = LazyLock::new(|| words(include_str!("../../../words/fr.json")));
static ITALIAN: LazyLock<Words> = LazyLock::new(|| words(include_str!("../../../words/it.json")));

fn words(file: &str) -> Words {
    serde_json::from_str(file).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "de")]
    German,
    #[serde(rename = "fr")]
    French,
    #[serde(rename = "it")]
    Italian,
}

impl Language {
    /// Out of the name that a system gives it, such as `de-CH` or `fr_CH.UTF-8`.
    pub fn of(name: &str) -> Self {
        match name.get(..2).unwrap_or_default().to_ascii_lowercase().as_str() {
            "de" => Self::German,
            "fr" => Self::French,
            "it" => Self::Italian,
            _ => Self::English,
        }
    }

    fn words(self) -> Option<&'static Words> {
        match self {
            Self::English => None,
            Self::German => Some(&GERMAN),
            Self::French => Some(&FRENCH),
            Self::Italian => Some(&ITALIAN),
        }
    }

    /// Says an English sentence, with these parts in the places of `{}`.
    pub fn say(self, english: &str, parts: &[&str]) -> String {
        let sentence = self.words().and_then(|words| words.get(english)).map_or(english, String::as_str);
        let mut parts = parts.iter();
        let mut said = String::new();
        for (number, piece) in sentence.split("{}").enumerate() {
            if number > 0 {
                said.push_str(parts.next().unwrap_or(&""));
            }
            said.push_str(piece);
        }
        said
    }

    /// Says a sentence that is complete already, such as an error.
    pub fn translate(self, sentence: &str) -> String {
        let Some(words) = self.words() else { return sentence.to_owned() };
        if words.contains_key(sentence) {
            return self.say(sentence, &[]);
        }
        let found = words.keys().find_map(|english| Some((english, parts(english, sentence)?)));
        let Some((english, parts)) = found else { return sentence.to_owned() };
        let parts: Vec<String> = parts.into_iter().map(|part| self.translate(part)).collect();
        self.say(english, &parts.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

/// What stands in the places of `{}`, if the sentence is this one.
fn parts<'a>(english: &str, sentence: &'a str) -> Option<Vec<&'a str>> {
    let mut pieces = english.split("{}");
    let mut rest = sentence.strip_prefix(pieces.next()?)?;
    let mut pieces: Vec<&str> = pieces.collect();
    let last = pieces.pop()?;
    let mut parts = Vec::new();
    for piece in pieces {
        let (part, behind) = rest.split_once(piece)?;
        parts.push(part);
        rest = behind;
    }
    parts.push(rest.strip_suffix(last)?);
    parts.iter().all(|part| !part.is_empty()).then_some(parts)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mountli_storage::Error;

    use super::*;

    const OTHERS: [Language; 3] = [Language::German, Language::French, Language::Italian];

    #[test]
    fn every_language_says_the_same_sentences() {
        let keys = |language: Language| language.words().unwrap().keys().collect::<Vec<_>>();
        for language in OTHERS {
            assert!(keys(language).len() > 200, "{language:?}");
            assert_eq!(keys(language), keys(Language::German), "{language:?}");
            for (english, other) in language.words().unwrap() {
                assert_eq!(english.matches("{}").count(), other.matches("{}").count(), "{english}");
            }
        }
    }

    #[test]
    fn a_sentence_is_translated_with_everything_in_it() {
        let refused = Error::Refused("this location is read only".to_owned()).to_string();
        assert_eq!(Language::German.translate(&refused), "Der Server lehnt das ab: dieser Ort ist nur zum Lesen");
        assert_eq!(Language::English.translate(&refused), refused);
        let locked = Error::Locked("Anna Muster".to_owned()).to_string();
        assert_eq!(Language::French.translate(&locked), "Anna Muster a ouvert ce fichier.");
        let locked = Error::Locked(String::new()).to_string();
        assert_eq!(Language::Italian.translate(&locked), "Qualcun altro ha aperto questo file.");
        assert_eq!(Language::German.translate("Nobody knows this."), "Nobody knows this.");
    }

    #[test]
    fn the_language_of_the_system_is_understood() {
        let names = ["de-CH", "fr_CH.UTF-8", "IT", "en-GB", "rm-CH", "C", ""];
        let [german, french, italian, rest @ ..] = names.map(Language::of);
        assert_eq!([german, french, italian], OTHERS);
        assert_eq!(rest, [Language::English; 4]);
    }
}
