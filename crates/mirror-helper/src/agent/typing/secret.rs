//! Texts that an agent typed with `secret`. No answer repeats one, not even when the app shows it.

use std::collections::VecDeque;
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use mirror_input::{Eyes, EyesError, Mark, Node, NodeKey, Role, Seen, Tree, Typed};
use serde_json::Value;

use super::super::Outcome;
use super::super::find::{is_unseen, narrow};
use super::super::observe::{Screen, one_line, with_line_breaks};

const HIDDEN: &str = "•••";
/// The last ones, and a call adds two at most: what was typed, and what the field made of it.
/// Only in memory, and gone with this process.
const KEPT: usize = 32;

/// Only the letters that count: see `Letters`.
struct Secret {
    text: Vec<char>,
    /// As a control may show it: also in one line, or only one of its lines.
    forms: Vec<Vec<char>>,
    /// Another text is in there too, so a part of it tells nothing.
    is_mixed: bool,
}

impl Secret {
    fn new(text: &str, is_mixed: bool) -> Self {
        let lines = text.lines().filter(|line| !is_short(line));
        let all = [text.to_owned(), one_line(text), with_line_breaks(text)];
        let all = all.iter().map(String::as_str).chain(lines);
        let mut forms: Vec<Vec<char>> = all.map(|form| Letters::of(form).plain).collect();
        forms.retain(|form| !form.is_empty());
        forms.dedup();
        Self {
            text: Letters::of(text).plain,
            forms,
            is_mixed,
        }
    }

    /// Whether a field that says this holds it. The app may have shortened it, or put it behind
    /// another text.
    fn is_in(&self, content: &Letters) -> bool {
        let is_part =
            || !self.is_mixed && !are_short(&content.plain) && holds(&self.text, &content.plain);
        let is_there = |form: &Vec<char>| !content.places_of(form).is_empty();
        content.plain == self.text || is_part() || self.forms.iter().any(is_there)
    }
}

#[derive(Default)]
pub struct Secrets(Mutex<VecDeque<Secret>>);

impl Secrets {
    pub fn add(&self, text: &str) {
        self.keep(Secret::new(text, false));
    }

    /// What a field says that also holds something else.
    pub fn add_mixed(&self, content: &str) {
        self.keep(Secret::new(content, true));
    }

    fn keep(&self, new: Secret) {
        if new.text.is_empty() {
            return;
        }
        let mut all = self.0.lock().unwrap();
        all.retain(|known| known.text != new.text);
        all.push_back(new);
        if all.len() > KEPT {
            all.pop_front();
        }
    }

    /// Whether a field that says this holds one of them.
    pub fn are_in(&self, content: &str) -> bool {
        any_in(&self.0.lock().unwrap(), content)
    }

    /// A field with a secret looks like one for a password. Other texts lose the secret.
    pub fn hide(&self, tree: &mut Tree) {
        let all = self.0.lock().unwrap();
        if all.is_empty() {
            return;
        }
        // Boxes with one letter of a code each.
        let contents = tree.nodes.iter().filter_map(content_of);
        let letters: String = contents.filter(|content| is_one_letter(content)).collect();
        let is_spread = any_in(&all, &letters);
        for node in &mut tree.nodes {
            let is_it = content_of(node).is_some_and(|content| {
                any_in(&all, content) || is_spread && is_one_letter(content)
            });
            if is_it {
                node.password = true;
                node.value = None;
            }
            let texts = [&mut node.value, &mut node.hint].into_iter().flatten();
            texts
                .chain([&mut node.label])
                .for_each(|text| cut_out(text, &all));
        }
        name_by_id(tree, &all);
    }

    /// For texts that are cut afterwards: a part of a secret would not be found any more.
    pub fn clear<'a>(&self, texts: impl IntoIterator<Item = &'a mut String>) {
        let all = self.0.lock().unwrap();
        texts.into_iter().for_each(|text| cut_out(text, &all));
    }

    /// For a text that was cut before: its end may be the beginning of a secret.
    pub fn clear_end(&self, text: &mut String) {
        self.clear([&mut *text]);
        let all = self.0.lock().unwrap();
        let letters = Letters::of(text);
        let forms = all.iter().flat_map(|secret| &secret.forms);
        let begun = forms.filter_map(|form| begun(&letters.plain, form)).max();
        let Some(length) = begun else { return };
        let from = letters.places[letters.plain.len() - length].start;
        text.truncate(from);
        text.push_str(HIDDEN);
    }

    pub fn strike(&self, outcome: Outcome) -> Outcome {
        let all = self.0.lock().unwrap();
        let strike = |text: &mut String| cut_out(text, &all);
        match outcome {
            Ok(mut done) => {
                strike(&mut done.text);
                each_text(&mut done.ok, &strike);
                Ok(done)
            }
            Err(mut error) => {
                strike(&mut error.message);
                if let Some(data) = &mut error.data {
                    each_text(data, &strike);
                }
                Err(error)
            }
        }
    }
}

fn each_text(value: &mut Value, change: &dyn Fn(&mut String)) {
    match value {
        Value::String(text) => change(text),
        Value::Array(all) => all.iter_mut().for_each(|one| each_text(one, change)),
        // Ours, and no text of the app: a short code may be a part of one by chance.
        Value::Object(all) => all
            .iter_mut()
            .filter(|(key, _)| !matches!(key.as_str(), "observation_id" | "ref"))
            .for_each(|(_, one)| each_text(one, change)),
        _ => {}
    }
}

fn any_in(all: &VecDeque<Secret>, content: &str) -> bool {
    let content = Letters::of(content);
    !content.plain.is_empty() && all.iter().any(|secret| secret.is_in(&content))
}

/// A control with nothing else to say is told by its id. That has to stay, because an agent finds the control by it. So
/// the control gets what is left of it for a text.
fn name_by_id(tree: &mut Tree, all: &VecDeque<Secret>) {
    let rest = |node: &Node| {
        let mut rest = node.id.clone()?;
        cut_out(&mut rest, all);
        (node.id.as_ref() != Some(&rest)).then_some(rest)
    };
    if tree.nodes.iter().all(|node| rest(node).is_none()) {
        return;
    }
    let screen = Screen::of(tree);
    let is_told_by_id = |&one: &usize| screen.is_unnamed(one) && screen.beside(one).is_none();
    let controls = (0..screen.controls.len()).filter(is_told_by_id);
    let names =
        controls.filter_map(|one| Some((screen.controls[one].node, rest(screen.node(one))?)));
    for (node, name) in names.collect::<Vec<_>>() {
        tree.nodes[node].label = name;
    }
}

fn content_of(node: &Node) -> Option<&str> {
    let is_field = node.field.is_some() || node.role == Role::TextField;
    node.value.as_deref().filter(|_| is_field)
}

fn is_one_letter(text: &str) -> bool {
    text.chars().count() == 1
}

/// One or two letters or digits are inside many words by chance, so they only count where they
/// stand alone. In Chinese, two are a whole name.
pub fn is_short(text: &str) -> bool {
    are_short(&Letters::of(text).plain)
}

fn are_short(letters: &[char]) -> bool {
    letters.len() < 3 && letters.iter().all(char::is_ascii)
}

fn holds(all: &[char], some: &[char]) -> bool {
    all.windows(some.len()).any(|part| part == some)
}

/// How many letters at the end of `text` are the beginning of `form`.
fn begun(text: &[char], form: &[char]) -> Option<usize> {
    let lengths = (1..=form.len()).rev();
    lengths
        .filter(|&length| !are_short(&form[..length]))
        .find(|&length| text.ends_with(&form[..length]))
}

/// The letters of a text as they are compared. An app may write a secret in capitals, put spaces into a number and take
/// others out. SecretWords.swift has the same rules for the words in a picture.
struct Letters<'a> {
    text: &'a str,
    plain: Vec<char>,
    /// Of each in the text.
    places: Vec<Range<usize>>,
}

impl<'a> Letters<'a> {
    fn of(text: &'a str) -> Self {
        let counts = |letter: char| !letter.is_whitespace() && !is_unseen(letter);
        let letters = text.char_indices().filter(|(_, letter)| counts(*letter));
        // Some get longer in lower case.
        let letters = letters.flat_map(|(at, letter)| {
            let place = at..at + letter.len_utf8();
            let plain = narrow(letter).to_lowercase();
            plain.map(move |plain| (plain, place.clone()))
        });
        let (plain, places) = letters.unzip();
        Self {
            text,
            plain,
            places,
        }
    }

    /// Where these are, counted in letters. There is at least one.
    fn places_of(&self, form: &[char]) -> Vec<Range<usize>> {
        let parts = self.plain.windows(form.len()).enumerate();
        let same = parts.filter(|(_, part)| *part == form);
        same.map(|(at, _)| at..at + form.len())
            .filter(|place| !are_short(form) || self.stands_alone(place))
            .collect()
    }

    fn stands_alone(&self, place: &Range<usize>) -> bool {
        let is_word = |letter: Option<char>| letter.is_some_and(|one| one.is_ascii_alphanumeric());
        let (first, last) = (&self.places[place.start], &self.places[place.end - 1]);
        let before = self.text[..first.start].chars().next_back();
        !is_word(before) && !is_word(self.text[last.end..].chars().next())
    }
}

/// What is hidden side by side is hidden as one.
fn cut_out(text: &mut String, all: &VecDeque<Secret>) {
    let letters = Letters::of(text);
    let mut hidden = vec![false; letters.plain.len()];
    for form in all.iter().flat_map(|secret| &secret.forms) {
        for place in letters.places_of(form) {
            hidden[place].fill(true);
        }
    }
    if !hidden.contains(&true) {
        return;
    }
    let mut rest = String::new();
    let mut from = 0;
    for (index, place) in letters.places.iter().enumerate() {
        if !hidden[index] {
            continue;
        }
        if index == 0 || !hidden[index - 1] {
            rest += &text[from..place.start];
            rest += HIDDEN;
        }
        from = place.end;
    }
    rest += &text[from..];
    *text = rest;
}

/// What an agent may see of a phone.
pub struct Discreet {
    pub eyes: Arc<dyn Eyes>,
    pub secrets: Arc<Secrets>,
}

impl Discreet {
    fn hide(&self, tree: Result<Tree, EyesError>) -> Result<Tree, EyesError> {
        tree.map(|mut tree| {
            self.secrets.hide(&mut tree);
            tree
        })
    }
}

type Quiet<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

impl Eyes for Discreet {
    fn check(&self) -> Seen<'_, ()> {
        self.eyes.check()
    }
    fn open(&self) -> Seen<'_, ()> {
        self.eyes.open()
    }
    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(async { self.hide(self.eyes.read().await) })
    }
    fn mark(&self) -> Seen<'_, Mark> {
        self.eyes.mark()
    }
    fn settled(&self, since: Mark) -> Seen<'_, Tree> {
        Box::pin(async move { self.hide(self.eyes.settled(since).await) })
    }
    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        self.eyes.set_text(field, text)
    }
    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        self.eyes.type_text(field, text)
    }
    fn select(&self, field: NodeKey, all: bool) -> Seen<'_, bool> {
        self.eyes.select(field, all)
    }
    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        self.eyes.submit(field)
    }
    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        self.eyes.turn(landscape)
    }
    fn rest(&self) -> Quiet<'_> {
        self.eyes.rest()
    }
    fn close(&self) -> Quiet<'_> {
        self.eyes.close()
    }
}

#[cfg(test)]
#[path = "secret_tests.rs"]
mod tests;
