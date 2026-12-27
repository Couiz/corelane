//! Turns the text of a skin's file into a [`Skin`].

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::colour::{between, on_light, read, spread};
use super::{
    Bars, BuiltIn, Colour, Colours, Letters, Look, MAX_BYTES, MAX_NAME_CHARS, MAX_PROBLEMS, ROWS,
    Skin, SkinError,
};

type Value<'i> = Spanned<DeValue<'i>>;

/// Reads a skin. What it leaves out comes from the skin it names, or else
/// from `base`.
pub(super) fn parse(text: &str, base: &Look) -> Result<Skin, Vec<SkinError>> {
    let mut problems = Vec::new();
    // Editors on Windows may put a byte order mark in front of the text.
    let read = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.len() > MAX_BYTES {
        let most = MAX_BYTES / 1024;
        problems.push((0, format!("the file is larger than {most} KiB")));
    } else {
        match DeTable::parse(read) {
            Ok(root) => {
                let skin = skin(root.get_ref(), base, &mut problems);
                if problems.is_empty() {
                    return Ok(skin);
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

/// Gives every problem its line and column, in the order of the file.
fn located(text: &str, mut problems: Vec<(usize, String)>) -> Vec<SkinError> {
    problems.sort_by_key(|(at, _)| *at);
    problems.truncate(MAX_PROBLEMS);
    problems
        .into_iter()
        .map(|(at, message)| {
            let before: String = text
                .char_indices()
                .take_while(|(i, _)| *i < at)
                .map(|(_, c)| c)
                .collect();
            let line = before.rsplit('\n').next().unwrap_or_default();
            SkinError {
                line: before.matches('\n').count() + 1,
                column: line.chars().count() + 1,
                message,
            }
        })
        .collect()
}

fn skin(root: &DeTable<'_>, base: &Look, problems: &mut Vec<(usize, String)>) -> Skin {
    let mut top = Table::new(root, "", problems);
    let name = top.text("name").map(str::trim).and_then(|name| {
        let fits = (1..=MAX_NAME_CHARS).contains(&name.chars().count());
        if !fits || name.chars().any(char::is_control) {
            let why = format!("a name has 1 to {MAX_NAME_CHARS} characters");
            top.wrong("name", &why);
            return None;
        }
        Some(name.to_owned())
    });
    let ids = BuiltIn::ALL.map(BuiltIn::id);
    let base = top
        .word("base", &ids)
        .and_then(|at| BuiltIn::ALL.get(at))
        .map_or(*base, |base| base.skin().look);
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
    // What the icon has on a light taskbar follows the colours that were
    // changed, unless the file has an opinion.
    if look.bars.rows != base.bars.rows {
        look.light.rows = look.bars.rows.map(|c| on_light(c, 3.5));
    }
    if look.bars.cap != base.bars.cap {
        look.light.cap = look.bars.cap.map_or(look.light.cap, |c| on_light(c, 5.4));
    }
    if look.colours.alert != base.colours.alert {
        look.light.alert = on_light(look.colours.alert, 7.);
    }
    if look.colours.stopped != base.colours.stopped {
        look.light.stopped = on_light(look.colours.stopped, 5.4);
    }
    if let Some(table) = light {
        let mut table = Table::new(table, "light-taskbar", problems);
        if let Some(rows) = table.ramp("bars") {
            look.light.rows = rows;
        }
        table.colour("cap", &mut look.light.cap);
        table.colour("alert", &mut look.light.alert);
        table.colour("stopped", &mut look.light.stopped);
        table.done();
    }
    if let Some(table) = style {
        let mut table = Table::new(table, "style", problems);
        if let Some(at) = table.word("edges", &["flat", "raised"]) {
            look.style.raised = at == 1;
        }
        if let Some(at) = table.word("title", &["plain", "stripes"]) {
            look.style.stripes = at == 1;
        }
        if let Some(glow) = table.switch("glow") {
            look.style.glow = glow;
        }
        if let Some(at) = table.word("letters", &["classic", "visitor"]) {
            look.style.letters = if at == 1 {
                Letters::Visitor
            } else {
                Letters::Classic
            };
        }
        table.done();
    }
    Skin { name, look }
}

fn colours(table: &mut Table<'_, '_, '_>, c: &mut Colours) {
    table.colour("title", &mut c.title);
    table.colour("muted", &mut c.muted);
    table.colour("screen", &mut c.screen);
    table.colour("text", &mut c.text);
    table.colour("selected", &mut c.selected);
    table.colour("hover", &mut c.hover);
    table.colour("game", &mut c.game);
    table.colour("apps", &mut c.apps);
    table.colour("alert", &mut c.alert);
    table.colour("stopped", &mut c.stopped);
    table.colour("scale", &mut c.scale);
    table.colour("number", &mut c.number);
    table.colour("key-text", &mut c.key_text);
    table.colour_or_none("dots", &mut c.dots);
    if let Some(all) = table.colours("stripes", 5) {
        c.stripes = spread(&all);
    }
    table.pair("window", &mut c.window, |only| only);
    table.pair("axis", &mut c.axis, |only| only);
    if table.pair("edge", &mut c.edge, |only| only) {
        // Keys look like the window they are on, unless the file says how.
        c.key_edge = spread(&c.edge);
    }
    if let Some(all) = table.colours("key-edge", 4) {
        c.key_edge = spread(&all);
    }
    let (text, screen, [window, _]) = (c.key_text, c.screen, c.window);
    table.pair("key", &mut c.key, |face| between(face, text, 1, 12));
    table.pair("lamp", &mut c.lamp, |on| between(on, screen, 2, 3));
    table.pair("close", &mut c.close, |_| window);
    table.done();
}

fn bars(table: &mut Table<'_, '_, '_>, bars: &mut Bars) {
    if let Some(rows) = table.ramp("colors") {
        bars.rows = rows;
    }
    table.colour_or_none("cap", &mut bars.cap);
    if let Some(at) = table.word("rows", &["solid", "split"]) {
        bars.split = at == 1;
    }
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

    /// Which of a few words the value is.
    fn word(&mut self, key: &'static str, words: &[&str]) -> Option<usize> {
        let text = self.text(key)?;
        let at = words.iter().position(|word| *word == text);
        if at.is_none() {
            let words: Vec<_> = words.iter().map(|word| format!("\"{word}\"")).collect();
            self.wrong(key, &format!("this has to be {}", words.join(" or ")));
        }
        at
    }

    fn switch(&mut self, key: &'static str) -> Option<bool> {
        let value = self.get(key)?;
        let DeValue::Boolean(on) = value.get_ref() else {
            self.wrong(key, "this has to be true or false");
            return None;
        };
        Some(*on)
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
        let one = std::slice::from_ref(value);
        let items = match value.get_ref() {
            DeValue::Array(list) if most > 1 => list.iter().collect(),
            _ => one.iter().collect::<Vec<_>>(),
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
    /// Returns whether there were any.
    fn pair(
        &mut self,
        key: &'static str,
        pair: &mut [Colour; 2],
        second: impl FnOnce(Colour) -> Colour,
    ) -> bool {
        match self.colours(key, 2).as_deref() {
            Some([one, two, ..]) => *pair = [*one, *two],
            Some([one]) => *pair = [*one, second(*one)],
            _ => return false,
        }
        true
    }

    fn ramp(&mut self, key: &'static str) -> Option<[Colour; ROWS]> {
        self.colours(key, ROWS).map(|all| spread(&all))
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
            // In an escaped form nothing in it can move the text around it.
            let name: String = name.escape_debug().take(MAX_NAME_CHARS).collect();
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
        let found = Skin::parse(text).unwrap_err();
        found.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn an_empty_file_is_the_base() {
        let base = BuiltIn::default().skin().look;
        for text in ["", "\u{feff}", "# nothing\n", "[colors]\n[bars]\n"] {
            let skin = Skin::parse(text).unwrap();
            assert_eq!((skin.name, skin.look), (None, base));
        }
    }

    #[test]
    fn what_a_file_says_goes_over_its_base() {
        let text = r##"
            name = " Ember "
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
            [style]
            edges = "flat"
            glow = false
            letters = "visitor"
        "##;
        let skin = Skin::parse(text).unwrap();
        let base = BuiltIn::Classic.skin().look;
        let look = skin.look;
        assert_eq!(skin.name.as_deref(), Some("Ember"));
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
        for row in look.light.rows {
            assert!(contrast(row, 0xee_ee_ee) >= 3.5);
        }
        assert_eq!(look.light.alert, base.light.alert);
        assert!(!look.style.raised && look.style.stripes && !look.style.glow);
        assert_eq!(look.style.letters, Letters::Visitor);
        let own = "[bars]\ncolors = \"#ffffff\"\n[light-taskbar]\nbars = \"#123456\"";
        assert_eq!(Skin::parse(own).unwrap().look.light.rows, [0x12_34_56; 16]);
    }

    #[test]
    fn every_problem_has_its_line_and_says_what_to_do() {
        let text = "\
nam = \"x\"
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
                "line 1: there is no `nam` at the top of the file; did you mean `name`?",
                "line 2: base: this has to be \"classic\"",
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
        let found = Skin::parse("name = \"ż\"\n  x = 1").unwrap_err();
        assert!(matches!(found.as_slice(), [e] if (e.line, e.column) == (2, 3)));
    }

    #[test]
    fn a_file_that_means_harm_is_turned_down_briefly() {
        let many: Vec<_> = (0..5000).map(|i| format!("k{i} = 1")).collect();
        let many = many.join("\n");
        assert_eq!(problems(&many).len(), MAX_PROBLEMS);
        assert_eq!(
            problems(&" ".repeat(MAX_BYTES + 1)),
            ["line 1: the file is larger than 64 KiB"]
        );
        for text in [
            "[colors",
            "name = \"a\\qb\"",
            "\0",
            "colors = 1",
            "name = \"\"",
            "name = \"a\\u0007\"",
            &format!("name = \"{}\"", "x".repeat(MAX_NAME_CHARS + 1)),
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
