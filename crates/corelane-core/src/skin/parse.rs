//! Turns the text of a skin's file into a [`Look`].

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::colour::{between, on_light, read, spread};
use super::{
    Bars, BuiltIn, Colour, Colours, Letters, Look, MAX_BYTES, MAX_NAME_CHARS, MAX_PROBLEMS, ROWS,
    SkinError,
};
use crate::text::plain;

type Value<'i> = Spanned<DeValue<'i>>;

/// Reads a skin. What it leaves out comes from the skin it names, or else
/// from `base`.
pub(super) fn parse(text: &str, base: &Look) -> Result<Look, Vec<SkinError>> {
    let mut problems = Vec::new();
    // Editors on Windows may put a byte order mark in front of the text.
    let read = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.len() > MAX_BYTES {
        let most = MAX_BYTES / 1024;
        problems.push((0, format!("the file is larger than {most} KiB")));
    } else {
        match DeTable::parse(read) {
            Ok(root) => {
                let look = look(root.get_ref(), base, &mut problems);
                if problems.is_empty() {
                    return Ok(look);
                }
            }
            Err(error) => {
                let at = error.span().map_or(0, |span| span.start);
                // The parser may use several lines. A menu has room for one.
                let message = error.message().split_whitespace();
                problems.push((at, message.collect::<Vec<_>>().join(" ")));
            }
        }
    }
    Err(located(read, problems))
}

/// Gives every problem its line, in the order of the file. Where there are
/// too many to list, the last line says how many were left out.
fn located(text: &str, mut problems: Vec<(usize, String)>) -> Vec<SkinError> {
    problems.sort_by_key(|(at, _)| *at);
    let left_out = problems.len().saturating_sub(MAX_PROBLEMS);
    if let Some((_, message)) = problems.get_mut(MAX_PROBLEMS).filter(|_| left_out > 1) {
        *message = format!("{left_out} more problems from here on");
        problems.truncate(MAX_PROBLEMS + 1);
    }
    let ends = |at| text.bytes().take(at).filter(|b| *b == b'\n').count();
    problems
        .into_iter()
        .map(|(at, message)| SkinError {
            line: ends(at) + 1,
            message,
        })
        .collect()
}

/// Has a colour that is made from others follow them, if this file changed
/// them. What the file says about it itself is read after this.
fn follow<S: PartialEq, T>(was: &S, now: &S, derived: &mut T, make: impl FnOnce(&S) -> T) {
    if was != now {
        *derived = make(now);
    }
}

fn look(root: &DeTable<'_>, base: &Look, problems: &mut Vec<(usize, String)>) -> Look {
    let mut top = Table::new(root, "", problems);
    let mut named = None;
    let ids = BuiltIn::ALL.map(|skin| (skin.id(), Some(skin)));
    top.word("base", &ids, &mut named);
    let base = named.map_or(*base, |skin| *skin.look());
    let [colors, bars, light, style] =
        ["colors", "bars", "light-taskbar", "style"].map(|name| top.table(name));
    top.done();

    let mut look = base;
    if let Some(table) = colors {
        colours(
            &mut Table::new(table, "colors", problems),
            &mut look.colours,
        );
    }
    if let Some(table) = bars {
        self::bars(&mut Table::new(table, "bars", problems), &mut look.bars);
    }
    let light_rows = |rows: &[Colour; ROWS]| rows.map(|c| on_light(c, 3.5));
    follow(
        &base.bars.rows,
        &look.bars.rows,
        &mut look.light.rows,
        light_rows,
    );
    let cap = look.light.cap;
    let light_cap = |now: &Option<Colour>| now.map_or(cap, |c| on_light(c, 5.4));
    follow(
        &base.bars.cap,
        &look.bars.cap,
        &mut look.light.cap,
        light_cap,
    );
    let (was, now) = (&base.colours, &look.colours);
    follow(&was.alert, &now.alert, &mut look.light.alert, |c| {
        on_light(*c, 7.)
    });
    follow(&was.stopped, &now.stopped, &mut look.light.stopped, |c| {
        on_light(*c, 5.4)
    });
    if let Some(table) = light {
        let mut table = Table::new(table, "light-taskbar", problems);
        table.rows("bars", &mut look.light.rows);
        table.colour("cap", &mut look.light.cap);
        table.colour("alert", &mut look.light.alert);
        table.colour("stopped", &mut look.light.stopped);
        table.done();
    }
    if let Some(table) = style {
        let mut table = Table::new(table, "style", problems);
        let style = &mut look.style;
        table.word(
            "edges",
            &[("flat", false), ("raised", true)],
            &mut style.raised,
        );
        table.word(
            "title",
            &[("plain", false), ("stripes", true)],
            &mut style.stripes,
        );
        table.switch("glow", &mut style.glow);
        let sets = [("classic", Letters::Classic), ("visitor", Letters::Visitor)];
        table.word("letters", &sets, &mut style.letters);
        table.done();
    }
    look
}

fn colours(table: &mut Table<'_, '_, '_>, c: &mut Colours) {
    let base = *c;
    table.colour("title", &mut c.title);
    table.colour("muted", &mut c.muted);
    table.colour("screen", &mut c.screen);
    table.colour("text", &mut c.text);
    table.colour("selected", &mut c.selected);
    table.colour("main", &mut c.main);
    table.colour("apps", &mut c.apps);
    table.colour("alert", &mut c.alert);
    table.colour("stopped", &mut c.stopped);
    table.colour("scale", &mut c.scale);
    table.colour("number", &mut c.number);
    table.colour("key-text", &mut c.key_text);
    table.colour_or_none("dots", &mut c.dots);
    table.ramp("stripes", &mut c.stripes);
    table.pair("window", &mut c.window, |only| only);
    table.pair("axis", &mut c.axis, |only| only);
    table.pair("edge", &mut c.edge, |only| only);
    // Keys look like the window they are on, and so does the plate of the
    // cross that closes it, unless the file says how.
    follow(&base.edge, &c.edge, &mut c.key_edge, |edge| spread(edge));
    table.ramp("key-edge", &mut c.key_edge);
    let (text, screen, [window, _]) = (c.key_text, c.screen, c.window);
    let [_, plate] = &mut c.close;
    follow(&base.window, &c.window, plate, |_| window);
    table.pair("close", &mut c.close, |_| window);
    table.pair("key", &mut c.key, |face| between(face, text, 1, 12));
    table.pair("lamp", &mut c.lamp, |on| between(on, screen, 2, 3));
    table.done();
}

fn bars(table: &mut Table<'_, '_, '_>, bars: &mut Bars) {
    table.rows("colors", &mut bars.rows);
    table.colour_or_none("cap", &mut bars.cap);
    table.word(
        "rows",
        &[("solid", false), ("split", true)],
        &mut bars.split,
    );
    table.colour_or_none("lines", &mut bars.lines);
    table.done();
}

/// One table of the file. It notes which keys were asked for, so that what
/// is left over can be reported.
struct Table<'t, 'i, 'p> {
    entries: &'t DeTable<'i>,
    name: &'static str,
    known: Vec<&'static str>,
    problems: &'p mut Vec<(usize, String)>,
}

impl<'t, 'i, 'p> Table<'t, 'i, 'p> {
    fn new(
        entries: &'t DeTable<'i>,
        name: &'static str,
        problems: &'p mut Vec<(usize, String)>,
    ) -> Self {
        Self {
            entries,
            name,
            known: Vec::new(),
            problems,
        }
    }

    fn get(&mut self, key: &'static str) -> Option<&'t Value<'i>> {
        self.known.push(key);
        self.entries.get(key)
    }

    /// Reports the value of a key that is there.
    fn wrong(&mut self, key: &'static str, why: &str) {
        let at = self.entries.get(key).map_or(0, |v| v.span().start);
        self.problems.push((at, format!("{key}: {why}")));
    }

    fn text(&mut self, key: &'static str) -> Option<&'t str> {
        let value = self.get(key)?;
        let DeValue::String(text) = value.get_ref() else {
            self.wrong(key, "this has to be text in quotes");
            return None;
        };
        Some(text)
    }

    /// One of a few words, each with what it stands for.
    fn word<T: Copy>(&mut self, key: &'static str, words: &[(&str, T)], to: &mut T) {
        let Some(text) = self.text(key) else {
            return;
        };
        if let Some((_, meant)) = words.iter().find(|(word, _)| *word == text) {
            *to = *meant;
        } else {
            let words: Vec<_> = words
                .iter()
                .map(|(word, _)| format!("\"{word}\""))
                .collect();
            self.wrong(key, &format!("this has to be {}", words.join(" or ")));
        }
    }

    fn switch(&mut self, key: &'static str, to: &mut bool) {
        match self.get(key).map(Spanned::get_ref) {
            None => {}
            Some(DeValue::Boolean(on)) => *to = *on,
            Some(_) => self.wrong(key, "this has to be true or false"),
        }
    }

    fn table(&mut self, key: &'static str) -> Option<&'t DeTable<'i>> {
        let value = self.get(key)?;
        let DeValue::Table(table) = value.get_ref() else {
            self.wrong(key, &format!("this has to be a table: [{key}]"));
            return None;
        };
        Some(table)
    }

    /// One colour, or a list of up to `most`. Never empty.
    fn colours(&mut self, key: &'static str, most: usize) -> Option<Vec<Colour>> {
        let value = self.get(key)?;
        let items: Vec<_> = match value.get_ref() {
            DeValue::Array(list) if most > 1 => list.iter().collect(),
            _ => vec![value],
        };
        if items.is_empty() || items.len() > most {
            self.wrong(key, &format!("this has to be 1 to {most} colours"));
            return None;
        }
        let mut found = Vec::new();
        for item in items {
            let colour = match item.get_ref() {
                DeValue::String(text) => read(text),
                _ => None,
            };
            if let Some(colour) = colour {
                found.push(colour);
            } else {
                let why = format!("{key}: a colour is written like \"#22b3d4\"");
                self.problems.push((item.span().start, why));
            }
        }
        (!found.is_empty()).then_some(found)
    }

    fn colour(&mut self, key: &'static str, colour: &mut Colour) {
        if let Some([only, ..]) = self.colours(key, 1).as_deref() {
            *colour = *only;
        }
    }

    fn colour_or_none(&mut self, key: &'static str, colour: &mut Option<Colour>) {
        let none = self.entries.get(key).is_some_and(
            |value| matches!(value.get_ref(), DeValue::String(text) if text.as_ref() == "none"),
        );
        if none {
            self.known.push(key);
            *colour = None;
        } else if let Some([only, ..]) = self.colours(key, 1).as_deref() {
            *colour = Some(*only);
        }
    }

    /// Two colours. A second one that is left out is made from the first.
    fn pair(
        &mut self,
        key: &'static str,
        pair: &mut [Colour; 2],
        second: impl FnOnce(Colour) -> Colour,
    ) {
        match self.colours(key, 2).as_deref() {
            Some([one, two, ..]) => *pair = [*one, *two],
            Some([one]) => *pair = [*one, second(*one)],
            _ => {}
        }
    }

    /// Up to as many colours as there are places, spread over them.
    fn ramp<const N: usize>(&mut self, key: &'static str, to: &mut [Colour; N]) {
        if let Some(all) = self.colours(key, N) {
            *to = spread(&all);
        }
    }

    /// The colours of the bars. The highest row is only for a cap, so fewer
    /// colours than rows end on the one below it.
    fn rows(&mut self, key: &'static str, to: &mut [Colour; ROWS]) {
        if let Some(all) = self.colours(key, ROWS) {
            *to = spread(&all);
            if all.len() < ROWS {
                let reached: [Colour; ROWS - 1] = spread(&all);
                for (row, colour) in to.iter_mut().zip(reached) {
                    *row = colour;
                }
            }
        }
    }

    /// Reports every key that was not asked for.
    fn done(&mut self) {
        for (key, _) in self.entries {
            let name: &str = key.get_ref();
            if self.known.contains(&name) {
                continue;
            }
            let place = match self.name {
                "" => "at the top of the file".to_owned(),
                name => format!("in [{name}]"),
            };
            let like = self
                .known
                .iter()
                .map(|known| (steps(known, name), *known))
                .min()
                .filter(|(steps, _)| *steps <= 2)
                .map(|(_, known)| format!("; did you mean `{known}`?"));
            let name: String = plain(name).chars().take(MAX_NAME_CHARS).collect();
            let why = format!("there is no `{name}` {place}{}", like.unwrap_or_default());
            self.problems.push((key.span().start, why));
        }
    }
}

/// How many letters have to be put in, taken out or changed to get from one
/// word to another. Long words are far from everything.
fn steps(a: &str, b: &str) -> usize {
    if b.len() > MAX_NAME_CHARS {
        return usize::MAX;
    }
    let mut row: Vec<usize> = (0..=b.chars().count()).collect();
    for (i, a) in (1..).zip(a.chars()) {
        let mut corner = std::mem::replace(row.first_mut().unwrap_or(&mut 0), i);
        let mut left = i;
        for (cell, b) in row.iter_mut().skip(1).zip(b.chars()) {
            let changed = corner + usize::from(a != b);
            corner = *cell;
            left = changed.min(left + 1).min(corner + 1);
            *cell = left;
        }
    }
    row.last().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::contrast;
    use super::*;

    fn problems(text: &str) -> Vec<String> {
        let found = Look::parse(text).unwrap_err();
        found.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_bar_at_full_load_has_the_last_of_a_few_colours() {
        let look = Look::parse("[bars]\ncolors = [\"#000010\", \"#ff0000\"]").unwrap();
        let [first, .., reached, cap] = look.bars.rows;
        assert_eq!((first, reached, cap), (0x10, 0xff_00_00, 0xff_00_00));
    }

    #[test]
    fn an_empty_file_is_the_base() {
        let base = *BuiltIn::default().look();
        for text in ["", "\u{feff}", "# nothing\n", "[colors]\n[bars]\n"] {
            assert_eq!(Look::parse(text), Ok(base));
        }
    }

    #[test]
    fn what_a_file_says_goes_over_its_base() {
        let text = r##"
            base = "classic"
            [colors]
            window = "#241916"
            edge = ["#554433", "#111111"]
            key = "#362620"
            dots = "none"
            [bars]
            colors = ["#9a2f12", "#ffd07a"]
            cap = "none"
            rows = "split"
            lines = "#404040"
            [style]
            edges = "flat"
            glow = false
            letters = "visitor"
        "##;
        let look = Look::parse(text).unwrap();
        let base = BuiltIn::Classic.look();
        assert_eq!(look.colours.window, [0x0024_1916; 2]);
        assert_eq!(look.colours.edge, [0x55_44_33, 0x11_11_11]);
        let [light, .., shade] = look.colours.key_edge;
        assert_eq!([light, shade], look.colours.edge);
        assert_eq!(look.colours.dots, None);
        assert_eq!(look.colours.text, base.colours.text);
        let [face, over] = look.colours.key;
        assert!(face == 0x0036_2620 && over != face);
        assert_eq!(look.bars.rows.first(), Some(&0x009a_2f12));
        assert_eq!(look.bars.rows.last(), Some(&0x00ff_d07a));
        assert_eq!((look.bars.cap, look.bars.split), (None, true));
        assert_eq!((look.bars.lines, base.bars.lines), (Some(0x40_40_40), None));
        for row in look.light.rows {
            assert!(contrast(row, 0xee_ee_ee) >= 3.5);
        }
        assert_eq!(look.light.alert, base.light.alert);
        assert!(!look.style.raised && look.style.stripes && !look.style.glow);
        assert_eq!(look.style.letters, Letters::Visitor);
        // What is made from another colour follows it, and only if it changed.
        let brown = Look::parse("[colors]\nwindow = \"#241916\"").unwrap();
        assert_eq!(brown.colours.close[1], 0x0024_1916);
        let same = "base = \"classic\"\n[colors]\nedge = [\"#666674\", \"#0f0f17\"]";
        assert_eq!(Look::parse(same).as_ref(), Ok(base));
        let own = "[bars]\ncolors = \"#ffffff\"\n[light-taskbar]\nbars = \"#123456\"";
        assert_eq!(Look::parse(own).unwrap().light.rows, [0x12_34_56; 16]);
    }

    #[test]
    fn every_problem_has_its_line_and_says_what_to_do() {
        let text = "\
bsae = \"x\"
base = \"other\"
[colors]
windw = \"#000000\"
text = \"red\"
title = 5
window = [\"#000\", \"#zzz\"]
stripes = []
[bars]
colors = [1, \"#fff\"]
rows = \"both\"
[style]
glow = \"yes\"
[pictures]
";
        assert_eq!(
            problems(text),
            [
                "line 1: there is no `bsae` at the top of the file; did you mean `base`?",
                "line 2: base: this has to be \"corelane\" or \"classic\"",
                "line 4: there is no `windw` in [colors]; did you mean `window`?",
                "line 5: text: a colour is written like \"#22b3d4\"",
                "line 6: title: a colour is written like \"#22b3d4\"",
                "line 7: window: a colour is written like \"#22b3d4\"",
                "line 8: stripes: this has to be 1 to 5 colours",
                "line 10: colors: a colour is written like \"#22b3d4\"",
                "line 11: rows: this has to be \"solid\" or \"split\"",
                "line 13: glow: this has to be true or false",
                "line 14: there is no `pictures` at the top of the file",
            ]
        );
        let found = Look::parse("# ż\n  x = 1").unwrap_err();
        assert!(matches!(found.as_slice(), [e] if e.line == 2));
    }

    #[test]
    fn a_file_that_means_harm_is_turned_down_briefly() {
        let many: Vec<_> = (0..5000).map(|i| format!("k{i} = 1")).collect();
        let many = many.join("\n");
        let found = problems(&many);
        assert_eq!(found.len(), MAX_PROBLEMS + 1);
        assert_eq!(
            found.last().unwrap(),
            "line 21: 4980 more problems from here on"
        );
        let few: Vec<_> = many.lines().take(MAX_PROBLEMS + 1).collect();
        let found = problems(&few.join("\n"));
        assert_eq!(found.len(), few.len());
        assert!(found.last().unwrap().contains("there is no `k20`"));
        assert_eq!(
            problems(&" ".repeat(MAX_BYTES + 1)),
            ["line 1: the file is larger than 64 KiB"]
        );
        for text in [
            "[colors",
            "base = \"a\\qb\"",
            "\0",
            "colors = 1",
            "base = \"a\\u0007\"",
            &format!("base = \"{}\"", "x".repeat(5000)),
            &format!("\"{}\" = 1", "\\u202e".repeat(500)),
            &format!("x = {}", "[".repeat(5000)),
        ] {
            for line in problems(text) {
                assert!(line.len() < 300, "{line}");
                assert!(!line.contains(char::is_control), "{line}");
            }
        }
    }

    #[test]
    fn words_that_are_alike() {
        assert_eq!(steps("window", "windw"), 1);
        assert_eq!(steps("text", "text"), 0);
        assert_eq!(steps("", "abc"), 3);
        assert_eq!(steps("name", &"x".repeat(1000)), usize::MAX);
    }
}
