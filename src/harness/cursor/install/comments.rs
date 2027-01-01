//! Comments in Cursor's hooks file: reads the file as Cursor does, and changes the
//! guard's hooks in it while every comment outside them stays.
//!
//! Text in, text out: it opens no file.

use crate::text;
use regex::{Captures, Regex};
use serde_json::{Map, Value, value::RawValue};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

/// Takes comments out as Cursor does: line comments first, and inside strings too.
pub(super) fn without_comments(bytes: &[u8]) -> Cow<'_, [u8]> {
    let text = String::from_utf8_lossy(bytes);
    Cow::Owned(replace_comments(&text, |_| String::new()).into_bytes())
}

fn replace_comments(text: &str, replacement: fn(&str) -> String) -> String {
    static LINE: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"//[^\n\r\u{2028}\u{2029}]*"));
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"(?s)/\*.*?\*/"));
    let replace = |comment: &Captures| replacement(&comment[0]);
    let text = LINE.replace_all(text, replace);
    BLOCK.replace_all(&text, replace).into_owned()
}

/// `text` with each hook that `is_ours` taken out of its event's list, and `new_hook`
/// added to the end of the list of each event in `new_hook_events`. `None` when the
/// result would not read as `want`, as when the hook's own path holds a `//`.
pub(super) fn edit_hooks(
    text: &str,
    is_ours: impl Fn(&Value) -> bool,
    new_hook: Option<&Value>,
    new_hook_events: &[&str],
    want: &Map<String, Value>,
) -> Option<String> {
    // Blanks in place of comments leave every value where it is in `text`.
    let blanked = replace_comments(text, |comment| " ".repeat(comment.len()));
    let file = Json { text: &blanked };
    let root = file.text.trim();
    let fields: Fields = serde_json::from_str(root).ok()?;
    let lists: Fields = match fields.get("hooks") {
        Some(hooks) => serde_json::from_str::<Option<Fields>>(hooks.get()).ok()?,
        None => None,
    }
    .unwrap_or_default();

    let mut edits = Vec::new();
    for (event, list) in &lists {
        let new_hook = new_hook.filter(|_| new_hook_events.contains(&event.as_str()));
        if new_hook.is_some() || new_hook_events.is_empty() {
            edits.extend(file.edit_list(list, &is_ours, new_hook)?);
        }
    }
    if let Some(new_hook) = new_hook {
        let absent = new_hook_events.iter();
        let absent = absent.filter(|event| !lists.contains_key(**event));
        let new_lists: Vec<String> = absent
            .map(|event| format!("\"{event}\": [{new_hook}]"))
            .collect();
        let mut new_fields = Vec::new();
        match fields.get("hooks") {
            Some(hooks) if hooks.get() != "null" => {
                edits.extend(file.add_fields(hooks.get(), &new_lists, lists.is_empty()));
            }
            Some(null) => {
                edits.push((
                    file.range(null.get()),
                    format!("{{{}}}", new_lists.join(", ")),
                ));
            }
            None => new_fields.push(format!("\"hooks\": {{{}}}", new_lists.join(", "))),
        }
        if !fields.contains_key("version") {
            new_fields.push("\"version\": 1".to_owned());
        }
        edits.extend(file.add_fields(root, &new_fields, fields.is_empty()));
    }

    let edited = apply(text, edits);
    let read: Map<String, Value> =
        serde_json::from_slice(&without_comments(edited.as_bytes())).ok()?;
    (read == *want).then_some(edited)
}

/// In place of what is removed, so that no `*/` and `/*` around it make a `//`.
const BLANK: &str = " ";

type Fields<'a> = BTreeMap<String, &'a RawValue>;

/// A range of the text, and what goes in its place.
type Edit = (Range<usize>, String);

/// JSON text that hands out the place of each value in it.
struct Json<'a> {
    text: &'a str,
}

impl Json<'_> {
    /// Where `part`, a slice of this text, is in it.
    fn range(&self, part: &str) -> Range<usize> {
        let start = part.as_ptr() as usize - self.text.as_ptr() as usize;
        start..start + part.len()
    }

    /// Puts `fields` first in `object`.
    fn add_fields(&self, object: &str, fields: &[String], object_is_empty: bool) -> Option<Edit> {
        if fields.is_empty() {
            return None;
        }
        let after_brace = self.range(object).start + 1;
        let comma = if object_is_empty { "" } else { "," };
        let text = format!("\n  {}{comma}", fields.join(",\n  "));
        Some((after_brace..after_brace, text))
    }

    /// Takes our hooks out of one event's `list`, with their commas, and adds `new_hook`.
    fn edit_list(
        &self,
        list: &RawValue,
        is_ours: impl Fn(&Value) -> bool,
        new_hook: Option<&Value>,
    ) -> Option<Vec<Edit>> {
        if list.get() == "null" {
            let new_list = new_hook.map(|hook| (self.range(list.get()), format!("[{hook}]")));
            return Some(new_list.into_iter().collect());
        }
        let Ok(hooks) = serde_json::from_str::<Vec<&RawValue>>(list.get()) else {
            // Not a list, so it has no hook of ours.
            return Some(Vec::new());
        };
        let mut edits = Vec::new();
        let mut last_kept = None;
        for (at, hook) in hooks.iter().enumerate() {
            match is_ours(&serde_json::from_str(hook.get()).ok()?) {
                true => edits.push((self.range(hook.get()), BLANK.to_owned())),
                false => last_kept = Some(at),
            }
        }
        // A comma stays when a kept hook is before it and another is after it.
        let ends: Vec<usize> = hooks.iter().map(|h| self.range(h.get()).end).collect();
        for (at, end) in ends.iter().enumerate().take(hooks.len().saturating_sub(1)) {
            let removed = edits.iter().any(|(range, _)| range.end == *end);
            if removed || last_kept == Some(at) {
                let comma = end + self.text[*end..].find(',')?;
                edits.push((comma..comma + 1, BLANK.to_owned()));
            }
        }
        // Last in the list, so that a comment stays beside the hook it is about.
        if let Some(new_hook) = new_hook {
            if let Some(at) = last_kept {
                edits.push((ends[at]..ends[at], ",".to_owned()));
            }
            let bracket = self.range(list.get()).end - 1;
            edits.push((bracket..bracket, format!(" {new_hook}")));
        }
        Some(edits)
    }
}

/// Makes `edits`, which do not overlap. At one place an addition goes before a removal.
fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut edited = String::new();
    let mut at = 0;
    for (range, replacement) in edits {
        edited.push_str(&text[at..range.start]);
        edited.push_str(&replacement);
        at = range.end;
    }
    edited + &text[at..]
}

#[cfg(test)]
mod tests;
