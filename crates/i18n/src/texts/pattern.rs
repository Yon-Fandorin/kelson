//! Reads the messages that `texts!` compiled.
//!
//! A message is a string in which the characters below a tab are marks and every other character
//! stands for itself. `texts::encode` of `kelson-macros` writes it and names the same marks.

use std::borrow::Cow;

use super::{commas::with_commas, plural::Plural, shown::Shown};

// The mark before the place of a value.
const VALUE: char = '\u{1}';

// The mark before the place of a value whose digits are grouped.
const GROUPED: char = '\u{2}';

// The mark before the place of the value that chooses a branch. Each branch consists of a key,
// `BRANCH`, a pattern and the end mark U+0005. The last has no key and serves as the default.
const SELECT: char = '\u{3}';

const BRANCH: char = '\u{4}';

// The pattern after this mark, up to the end mark U+0005, supplies the value.
const TEXT: char = '\u{6}';

// The mark before the letter that stands for a control character below a tab.
const ESCAPE: char = '\u{8}';

// The place of the first value, above every mark.
const FIRST_PLACE: u32 = 0x20;

// The values that the caller of a message passes.
pub trait Values {
    // Returns the value at `place`, as it is shown, and its name, or `None` if the caller did not
    // pass it.
    fn get(&self, place: usize) -> Option<(&'static str, Shown<'_>)>;
}

// What takes a rendered message, piece by piece.
pub trait Output {
    // Takes what the message writes.
    fn literal(&mut self, text: Cow<'static, str>);

    // Takes the value `name` of the caller.
    fn value(&mut self, name: &'static str, text: Cow<'_, str>);
}

// A whole text. One that a single literal makes up stays borrowed.
impl Output for Cow<'static, str> {
    fn literal(&mut self, text: Cow<'static, str>) {
        *self += text;
    }

    fn value(&mut self, _: &'static str, text: Cow<'_, str>) {
        self.to_mut().push_str(&text);
    }
}

// Writes `message` to `out`, or returns `None` if it needs a value that `values` lacks, after it
// has written a part of the message. `plural` is the rule of its language, if a message there
// chooses by category.
pub fn write(
    message: &'static str,
    values: &dyn Values,
    plural: Option<Plural>,
    out: &mut dyn Output,
) -> Option<()> {
    let mut reader = Reader {
        rest: message,
        values,
        plural,
    };

    reader.pattern(Some(out))
}

struct Reader<'a> {
    // What is left of the message.
    rest: &'static str,
    values: &'a dyn Values,
    plural: Option<Plural>,
}

impl<'a> Reader<'a> {
    // Reads up to the end of a pattern, and writes it if there is an `out`.
    fn pattern(&mut self, mut out: Option<&mut dyn Output>) -> Option<()> {
        loop {
            // No byte of a character beyond ASCII is that small, and bytes take less time.
            let end = self
                .rest
                .bytes()
                .position(|byte| byte < b'\t')
                .unwrap_or(self.rest.len());
            let literal = self.rest.get(..end)?;
            self.rest = self.rest.get(end..)?;
            if let Some(out) = &mut out
                && !literal.is_empty()
            {
                out.literal(Cow::Borrowed(literal));
            }

            match self.next() {
                Some(mark @ (VALUE | GROUPED)) => {
                    let operand = self.operand(out.is_some())?;
                    if let (Some(out), Some(operand)) = (&mut out, operand) {
                        put(*out, operand, mark == GROUPED);
                    }
                },
                Some(SELECT) => {
                    let on = self.operand(out.is_some())?;
                    // A select being rendered stays open until it chooses a branch.
                    let mut open = on.is_some();
                    loop {
                        let key = self.key();
                        let chosen = open
                            && (key.is_empty()
                                || on.as_ref().is_some_and(|on| self.chooses(&on.shown, key)));
                        match &mut out {
                            Some(out) if chosen => self.pattern(Some(&mut **out))?,
                            _ => self.pattern(None)?,
                        }

                        open &= !chosen;
                        if key.is_empty() {
                            break;
                        }
                    }
                },
                Some(ESCAPE) => {
                    let control = self.next().and_then(|letter| u8::try_from(letter).ok());
                    if let (Some(out), Some(control)) = (&mut out, control) {
                        out.literal(Cow::Owned(char::from(control & 0x1f).to_string()));
                    }
                },
                // U+0005 ends a branch or a nested text. At the end of a message nothing remains.
                _ => return Some(()),
            }
        }
    }

    // Reads what a mark refers to. Without `wanted` it only passes over it, and returns
    // `Some(None)`, since a branch that is not chosen needs no values.
    fn operand(&mut self, wanted: bool) -> Option<Option<Operand<'a>>> {
        let place = self.next()?;
        if place == TEXT {
            let mut text = Cow::Borrowed("");
            self.pattern(wanted.then_some(&mut text))?;
            let shown = Shown {
                text,
                by_number: false,
                by_name: true,
            };

            return Some(wanted.then_some(Operand { name: None, shown }));
        }

        if !wanted {
            return Some(None);
        }

        let place = usize::try_from(u32::from(place).checked_sub(FIRST_PLACE)?).ok()?;
        let (name, shown) = self.values.get(place)?;

        Some(Some(Operand {
            name: Some(name),
            shown,
        }))
    }

    // Returns whether the value chooses the branch `key`, a number or a name.
    fn chooses(&self, shown: &Shown<'_>, key: &str) -> bool {
        let named = key.starts_with(|c: char| c.is_ascii_alphabetic());

        match (shown.by_number, named) {
            (true, true) => self.plural.map_or("other", |plural| plural(&shown.text)) == key,
            // Zero may have a sign.
            (true, false) => shown.text == key || key == "0" && shown.text == "-0",
            (false, true) => shown.by_name && shown.text == key,
            (false, false) => false,
        }
    }

    // Reads the key of the next branch, which is empty for the last one.
    fn key(&mut self) -> &'static str {
        let (key, rest) = self.rest.split_once(BRANCH).unwrap_or_default();
        self.rest = rest;

        key
    }

    fn next(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let next = chars.next();
        self.rest = chars.as_str();

        next
    }
}

// What a mark refers to.
struct Operand<'a> {
    // The name of the value of the caller, or `None` for a text that the message spells.
    name: Option<&'static str>,
    shown: Shown<'a>,
}

// Writes a value, or a text that the message spells and chose to show.
fn put(out: &mut dyn Output, operand: Operand<'_>, grouped: bool) {
    let Shown {
        text, by_number, ..
    } = operand.shown;
    let text = match grouped.then(|| with_commas(&text, by_number)).flatten() {
        Some(grouped) => Cow::Owned(grouped),
        None => text,
    };

    match operand.name {
        Some(name) => out.value(name, text),
        None => out.literal(Cow::Owned(text.into_owned())),
    }
}
