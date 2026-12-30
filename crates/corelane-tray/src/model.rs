//! What the notification area shows and what corelane decides there,
//! worked out from what corelane is doing. Nothing here touches Windows,
//! so all of it can be tested.

use std::path::Path;
use std::time::{Duration, Instant};

use corelane_core::config::{Hotkey, Hotkeys};
use corelane_core::skin::files::{self, Choice};

use crate::flyout::{Called, Part, Turned, View};

/// What corelane is doing, as far as its icon tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Looking at every process for the first time.
    Starting,
    /// Placing programs as the configuration says.
    Running,
    /// Placing nothing until it is told to go on; everything is put back.
    Paused,
    /// Not placing anything, and why.
    Stopped(String),
}

/// Something the icon is to say in a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// corelane stopped, and why.
    Stopped(String),
    /// Something else worth a line, such as a hotkey that could not do
    /// what it is for.
    Note(String),
}

/// One thing to do with the icon's notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Take back what waits to be shown: it is no longer so.
    Withdraw,
    /// Hand on something to show.
    Tell(Notice),
}

/// The status, and what is still to be told about it.
///
/// Whoever shows the status may look late, and then sees only where things
/// ended up: a start that failed at once looks like nothing happened. What
/// must not be missed that way, that corelane stopped and why, is kept
/// here until it is handed on.
///
/// Handing it on is not showing it. Windows may show a notification
/// later, or never, and does not say which of the things it was handed it
/// has shown. So nothing here depends on being told. Instead:
///
/// - The reason corelane stopped stays with the icon it was handed to. If
///   that icon is lost, or taken for lost because it would not answer,
///   while it is still the reason, it is handed on again, at the price of
///   being seen twice by someone who had seen it.
/// - Whatever was handed on is taken back before anything else is said
///   once it is no longer so: corelane is at work again, or stopped for
///   another reason, or the icon it went to may be gone. Taking back what
///   is not there does nothing, so it is done whenever it may be needed.
#[derive(Debug)]
pub struct Board {
    status: Status,
    /// Why corelane stopped, not handed on yet.
    news: Option<String>,
    /// The same, once it is handed on, for as long as it is still why
    /// corelane is not running.
    handed: Option<String>,
    /// Something else to say, not handed on yet. It gives way to `news`.
    note: Option<String>,
    /// Whether what was handed on is to be taken back.
    withdraw: bool,
}

impl Board {
    /// A board that says corelane is starting.
    #[must_use]
    pub fn new() -> Self {
        Self {
            status: Status::Starting,
            news: None,
            handed: None,
            note: None,
            withdraw: false,
        }
    }

    /// What corelane is doing.
    #[must_use]
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// What was handed on is no longer to be shown.
    fn retire(&mut self) {
        if self.handed.take().is_some() {
            self.withdraw = true;
        }
    }

    /// Changes the status. That it stopped is news each time it happens,
    /// and the latest takes the place of an earlier one. Once corelane is
    /// at work again there is nothing left to tell.
    pub fn set(&mut self, status: Status) {
        match &status {
            Status::Stopped(why) => {
                self.retire();
                self.news = Some(why.clone());
            }
            Status::Running | Status::Paused => {
                self.retire();
                self.news = None;
            }
            // It may yet fail, and what was to be told stays true till
            // then.
            Status::Starting => {}
        }
        self.status = status;
    }

    /// Why corelane stopped need not be told: whoever wants to know sees it.
    pub fn hush(&mut self) {
        self.news = None;
    }

    /// Asks for something else to be said. The latest takes the place of
    /// one that was not handed on yet.
    pub fn note(&mut self, text: String) {
        self.note = Some(text);
    }

    /// The next thing to do with the icon's notifications, until there is
    /// none. Taking back comes before anything new, which would otherwise
    /// wait behind what is no longer so. That corelane stopped comes
    /// before a note, and a note that waited behind it is dropped: the
    /// note is in the log.
    ///
    /// A step that could not be carried out is given back with
    /// [`Board::failed`].
    pub fn step(&mut self) -> Option<Step> {
        if std::mem::take(&mut self.withdraw) {
            return Some(Step::Withdraw);
        }
        match (self.news.take(), self.note.take()) {
            (Some(why), _) => {
                self.handed = Some(why.clone());
                Some(Step::Tell(Notice::Stopped(why)))
            }
            (None, Some(text)) => Some(Step::Tell(Notice::Note(text))),
            (None, None) => None,
        }
    }

    /// A step could not be carried out: the icon would not take it. What
    /// was to be taken back still is; why corelane stopped is seen to by
    /// [`Board::unsent`], which follows; a note is let go, being in the
    /// log.
    pub fn failed(&mut self, step: &Step) {
        if *step == Step::Withdraw {
            self.withdraw = true;
        }
    }

    /// The icon is gone, or is taken for gone, and with it whatever it
    /// was handed and had not shown. Why corelane stopped is told again,
    /// unless there is newer or corelane is no longer stopped for it.
    /// Notes are not: they are in the log.
    ///
    /// The icon may turn out to be there after all, with what it was
    /// handed still waiting. So that is taken back first, whichever it
    /// is.
    pub fn unsent(&mut self) {
        let Some(handed) = self.handed.take() else {
            return;
        };
        self.withdraw = true;
        let still_true = matches!(&self.status, Status::Stopped(why) if *why == handed);
        if self.news.is_none() && still_true {
            self.news = Some(handed);
        }
    }
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}

/// Keeps something that anyone can ask for, as often as they like, from
/// being done more often than once in a while.
///
/// The first time it is asked for it is done at once: the one who asks is
/// most likely Windows, and has a reason. After that it is not done again
/// until `apart` has passed, however often it is asked for; whoever uses
/// this sees to it that what was asked for in between is not lost. So a
/// flood of requests costs one piece of work in every `apart`, not one for
/// each.
#[derive(Debug, Clone, Copy)]
pub struct Throttle {
    apart: Duration,
    /// When it was last done.
    last: Option<Instant>,
}

impl Throttle {
    /// One that lets a thing be done once in every `apart`.
    #[must_use]
    pub const fn new(apart: Duration) -> Self {
        Self { apart, last: None }
    }

    /// Whether what is asked for at `now` is to be done at once. If it
    /// is, it counts as done at `now`.
    pub fn admit(&mut self, now: Instant) -> bool {
        let due = self.due(now);
        if due {
            self.last = Some(now);
        }
        due
    }

    /// Whether what is asked for at `now` would be done at once.
    #[must_use]
    pub fn due(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|last| now.saturating_duration_since(last) >= self.apart)
    }
}

/// How serving ended when corelane left the notification area.
///
/// Leaving tells whoever serves to stop, which puts everything back, and
/// waits for that, but not for ever: the person wants corelane gone, or
/// Windows is shutting down. When the wait is given up the program ends
/// all the same, and whoever serves ends with it, wherever it had got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parting {
    /// Serving had ended, or nothing was being served.
    Ended,
    /// Serving had ended, and had said that not everything was put back,
    /// or that the record of it could not be brought up to date.
    NotAllBack,
    /// Serving had not ended when the wait for it was given up.
    Unfinished,
}

impl Parting {
    /// How serving that did end left things: `all_back` is whether it put
    /// everything back and has the record to show for it.
    #[must_use]
    pub fn ended(all_back: bool) -> Self {
        if all_back {
            Self::Ended
        } else {
            Self::NotAllBack
        }
    }

    /// What the log says about it; `None` when there is nothing to add to
    /// what whoever served said itself.
    ///
    /// Only what is known. Whether everything was put back, and whether
    /// what was not is on record, is known to whoever serves and to
    /// nobody else, and it was not heard from. What is known is what puts
    /// things back whichever it is.
    #[must_use]
    pub fn last_words(self) -> Option<&'static str> {
        match self {
            // Whoever served has said how many settings stay on record.
            Self::Ended | Self::NotAllBack => None,
            Self::Unfinished => Some(
                "corelane did not stop in time. What it had changed may still be in place: \
                 start corelane again, or run `corelane reset`, to put it back.",
            ),
        }
    }

    /// Whether the program ends as one that failed. It does when it left
    /// without knowing that everything was put back, and when it knows
    /// that not everything was: whoever started it, or looks at how it
    /// ended, is not told that all is well.
    #[must_use]
    pub fn is_failure(self) -> bool {
        self != Self::Ended
    }
}

/// Windows as far as hotkeys go: something that gives a key combination
/// to one asker at a time.
pub trait Registrar {
    /// Gives back what was had for a purpose, if anything.
    fn release(&mut self, press: Press);

    /// Asks for a key combination for a purpose. Returns whether it was
    /// given.
    fn claim(&mut self, press: Press, hotkey: Hotkey) -> bool;
}

/// Has the hotkeys of a configuration take the place of those that were
/// had so far. Returns the ones that were given, and those that were not.
///
/// Everything is given back before anything is asked for: a combination
/// may move from one purpose to the other, and would be refused while the
/// other still has it.
pub fn rebind(asked: &Hotkeys, registrar: &mut impl Registrar) -> (Hotkeys, Vec<Hotkey>) {
    for press in Press::ALL {
        registrar.release(press);
    }
    let mut bound = Hotkeys::default();
    let mut refused = Vec::new();
    for press in Press::ALL {
        let Some(hotkey) = press.key(asked) else {
            continue;
        };
        if registrar.claim(press, hotkey) {
            match press {
                Press::Pause => bound.pause = Some(hotkey),
                Press::Reload => bound.reload = Some(hotkey),
            }
        } else {
            refused.push(hotkey);
        }
    }
    (bound, refused)
}

/// The hotkeys that are still had once the status is `status`, of those
/// that were `bound`: all of them while corelane serves, and none when it
/// has stopped, for then they are given back.
///
/// A combination that is had reaches no other program, the game in front
/// included. That is worth it while pressing one does something. When
/// nothing is served there is nobody to pause and nobody to hand a
/// configuration to, so the keys would be taken from every program for
/// nothing. They are asked for again, with [`rebind`], when corelane is
/// started.
pub fn held_in(status: &Status, bound: Hotkeys, registrar: &mut impl Registrar) -> Hotkeys {
    if !matches!(status, Status::Stopped(_)) || bound.is_empty() {
        return bound;
    }
    let (kept, _) = rebind(&Hotkeys::default(), registrar);
    kept
}

/// What can be chosen from the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Put everything back and place nothing for a while.
    Pause,
    /// Go on placing after a pause.
    Resume,
    /// Try again to place programs, after it could not be done.
    Start,
    /// Read the configuration again.
    Reload,
    /// Say why nothing is being placed.
    Why,
    /// Open the configuration in an editor.
    Edit,
    /// Change between the larger and the smaller letters.
    LargeLetters,
    /// Make a skin and open it in an editor.
    NewSkin,
    /// Open the folder of the skins.
    SkinsFolder,
    /// Show the last lines of the log.
    Activity,
    /// Put everything back and leave.
    Exit,
}

impl Action {
    /// Every action, in the order of their numbers.
    const ALL: [Self; 11] = [
        Self::Pause,
        Self::Resume,
        Self::Start,
        Self::Reload,
        Self::Why,
        Self::Edit,
        Self::Activity,
        Self::Exit,
        Self::NewSkin,
        Self::SkinsFolder,
        Self::LargeLetters,
    ];

    /// The number a menu item of this action has. Never zero, which is
    /// what Windows gives for a menu that was closed without a choice.
    #[must_use]
    pub fn id(self) -> u32 {
        match self {
            Self::Pause => 1,
            Self::Resume => 2,
            Self::Start => 3,
            Self::Reload => 4,
            Self::Why => 5,
            Self::Edit => 6,
            Self::Activity => 7,
            Self::Exit => 8,
            Self::NewSkin => 9,
            Self::SkinsFolder => 10,
            Self::LargeLetters => 11,
        }
    }

    /// The action a menu item's number stands for.
    #[must_use]
    pub fn from_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }

    /// What the menu item says. The letter after `&` chooses the item from
    /// the keyboard; no two items of one menu share it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pause => "&Pause",
            Self::Resume => "&Resume",
            Self::Start => "&Start",
            Self::Reload => "Re&load configuration",
            Self::Why => "&Why is it not running?",
            Self::Edit => "&Edit configuration",
            Self::LargeLetters => "&Large letters",
            Self::NewSkin => "&New skin",
            Self::SkinsFolder => "&Open skins folder",
            Self::Activity => "Show recent &activity",
            Self::Exit => "E&xit",
        }
    }
}

/// What a hotkey is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Pause, or go on when paused.
    Pause,
    /// Read the configuration again.
    Reload,
}

impl Press {
    /// Both, in the order of their numbers.
    pub const ALL: [Self; 2] = [Self::Pause, Self::Reload];

    /// The number the hotkey is registered under.
    #[must_use]
    pub fn id(self) -> i32 {
        match self {
            Self::Pause => 1,
            Self::Reload => 2,
        }
    }

    /// The hotkey a number stands for.
    #[must_use]
    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|press| press.id() == id)
    }

    /// The key combination for it among `keys`, if there is one.
    #[must_use]
    pub fn key(self, keys: &Hotkeys) -> Option<Hotkey> {
        match self {
            Self::Pause => keys.pause,
            Self::Reload => keys.reload,
        }
    }

    /// What pressing it does in a status; `None` when there is nothing it
    /// could do.
    #[must_use]
    pub fn action(self, status: &Status) -> Option<Action> {
        match (self, status) {
            // Nothing is being placed, so there is nothing to pause and
            // nobody to hand a configuration to. The hotkeys are given
            // back then, see [`held_in`]; this is for a press that was
            // already on its way.
            (_, Status::Stopped(_)) => None,
            (Self::Pause, Status::Paused) => Some(Action::Resume),
            (Self::Pause, Status::Starting | Status::Running) => Some(Action::Pause),
            (Self::Reload, _) => Some(Action::Reload),
        }
    }
}

/// What a menu item says, with the hotkey that does the same after it.
#[must_use]
pub fn label(action: Action, keys: &Hotkeys) -> String {
    let press = match action {
        Action::Pause | Action::Resume => Some(Press::Pause),
        Action::Reload => Some(Press::Reload),
        _ => None,
    };
    match press.and_then(|press| press.key(keys)) {
        // What follows a tab is shown at the right edge of the menu.
        Some(hotkey) => format!("{}\t{hotkey}", action.label()),
        None => action.label().to_owned(),
    }
}

/// What was chosen from the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    /// One of the actions.
    Action(Action),
    /// The skin at this place among those the menu was made with.
    Skin(usize),
    /// What a part of the core map shows.
    View(View),
}

impl Chosen {
    /// The number of the first skin. The actions have smaller ones.
    const SKINS: u32 = 100;
    /// The number of the first view of the core map, above the actions.
    const VIEWS: u32 = 90;

    /// The number the menu item has. Never zero, like that of an action.
    #[must_use]
    pub fn id(self) -> u32 {
        match self {
            Self::Action(action) => action.id(),
            Self::View(view) => (Self::VIEWS..)
                .zip(View::ALL)
                .find(|(_, other)| *other == view)
                .map_or(0, |(id, _)| id),
            Self::Skin(at) => u32::try_from(at)
                .unwrap_or(u32::MAX)
                .saturating_add(Self::SKINS),
        }
    }

    /// What a menu item's number stands for.
    #[must_use]
    pub fn from_id(id: u32) -> Option<Self> {
        let mut views = (Self::VIEWS..).zip(View::ALL);
        if let Some((_, view)) = views.find(|(number, _)| *number == id) {
            return Some(Self::View(view));
        }
        match id.checked_sub(Self::SKINS) {
            Some(at) => usize::try_from(at).ok().map(Self::Skin),
            None => Action::from_id(id).map(Self::Action),
        }
    }
}

/// One line of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Says what corelane is doing; cannot be chosen.
    Title(String),
    /// A line between groups of items.
    Separator,
    /// Something to choose.
    Item(Action),
    /// A skin to choose.
    Skin {
        /// Its place among all of them.
        at: usize,
        /// What it is called. Every `&` is doubled: a single one would
        /// underline the letter after it.
        name: String,
        /// Whether it is the one in use.
        worn: bool,
    },
    /// Something a part of the core map can show.
    View {
        /// What that is.
        view: View,
        /// What it says. For the title the text itself is at the right edge.
        label: String,
        /// Whether it is the one shown.
        worn: bool,
    },
    /// Whether the letters are the larger ones, or nothing if the skin in use
    /// has letters of one size only.
    LargeLetters(Option<bool>),
    /// More of the menu behind one item, with what that says.
    More(&'static str, Vec<Self>),
}

/// corelane's name with its version, as the menu and the messages show it.
#[must_use]
pub fn name() -> String {
    format!("corelane {}", env!("CARGO_PKG_VERSION"))
}

/// The word for a status.
fn word(status: &Status) -> &'static str {
    match status {
        Status::Starting => "starting",
        Status::Running => "running",
        Status::Paused => "paused",
        Status::Stopped(_) => "not running",
    }
}

/// The menu of a part of the core map: everything it can show. That of the
/// title is for a program of this name and with this file, and has both in
/// full, also where the title has no room for them.
#[must_use]
pub fn views(part: Part, turned: Turned, name: &str, file: &str) -> Vec<Entry> {
    let entry = |view| {
        let label = match view {
            View::Load => "Processor &load".to_owned(),
            View::Time => "&Running time".to_owned(),
            View::Now => "Cores &now".to_owned(),
            View::Minute => "Last &minute".to_owned(),
            View::Kind => "What the &title is".to_owned(),
            View::Busiest => "&Busiest in the background".to_owned(),
            View::Title(Called::Name) => format!("&Name\t{}", name.replace('&', "&&")),
            View::Title(Called::File) => format!("&Process\t{}", file.replace('&', "&&")),
            View::Title(Called::Both) => "&Both".to_owned(),
        };
        Entry::View {
            view,
            label,
            worn: turned.shows(view),
        }
    };
    let all = View::ALL.into_iter();
    all.filter(|view| view.part() == part).map(entry).collect()
}

/// The menu for a status, top to bottom, with these skins to choose from,
/// the one in use, and whether its letters are the larger ones, if they come
/// in two sizes.
#[must_use]
pub fn menu(status: &Status, skins: &[Choice], worn: &Choice, large: Option<bool>) -> Vec<Entry> {
    let mut wardrobe: Vec<_> = (0..)
        .zip(skins)
        .map(|(at, skin)| Entry::Skin {
            at,
            name: skin.name().replace('&', "&&"),
            worn: files::same(skin.id(), worn.id()),
        })
        .collect();
    wardrobe.extend([
        Entry::Separator,
        Entry::LargeLetters(large),
        Entry::Separator,
        Entry::Item(Action::NewSkin),
        Entry::Item(Action::SkinsFolder),
    ]);
    let own = match status {
        Status::Starting | Status::Running => [Action::Pause, Action::Reload],
        Status::Paused => [Action::Resume, Action::Reload],
        Status::Stopped(_) => [Action::Start, Action::Why],
    };
    let mut entries = vec![
        Entry::Title(format!("{}: {}", name(), word(status))),
        Entry::Separator,
    ];
    entries.extend(own.map(Entry::Item));
    entries.extend([
        Entry::Item(Action::Edit),
        Entry::More("S&kin", wardrobe),
        Entry::Item(Action::Activity),
        Entry::Separator,
        Entry::Item(Action::Exit),
    ]);
    entries
}

/// What shows when the pointer rests on the icon.
#[must_use]
pub fn tooltip(status: &Status) -> String {
    match status {
        Status::Paused => "corelane: paused, nothing is placed".to_owned(),
        status => format!("corelane: {}", word(status)),
    }
}

/// What the icon looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// Three lanes: programs are being placed.
    Lanes,
    /// Two upright bars: paused.
    Pause,
    /// A square: not running.
    Stop,
}

impl Glyph {
    /// The look for a status.
    #[must_use]
    pub fn of(status: &Status) -> Self {
        match status {
            Status::Starting | Status::Running => Self::Lanes,
            Status::Paused => Self::Pause,
            Status::Stopped(_) => Self::Stop,
        }
    }
}

/// The first `most` lines of `text`, and how many more there are, for a
/// message that must fit on a screen.
#[must_use]
pub fn brief(text: &str, most: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= most {
        return lines.join("\n");
    }
    let left_out = lines.len() - most;
    format!(
        "{}\n({left_out} more {} in the log)",
        lines[..most].join("\n"),
        if left_out == 1 {
            "line is"
        } else {
            "lines are"
        }
    )
}

/// How to read all of the log, for someone who was shown the end of it.
/// `log` is the log file.
///
/// The way that comes to mind first is a trap. The log is in corelane's
/// data directory, which only administrators can open. File Explorer, in
/// front of a folder like that, offers an administrator to continue, and
/// then writes an entry for their account into the folder's access list
/// for good. corelane refuses a data directory that grants anyone but
/// Administrators and SYSTEM anything, so it would not start again until
/// the folder was deleted. A program that has administrator rights itself
/// reads the file without changing anything.
#[must_use]
pub fn reading_the_log(log: &Path) -> String {
    format!(
        "To read the whole log, run this in an elevated terminal:\n\nnotepad \"{}\"\n\nDo not \
         open its folder in File Explorer instead. Explorer offers to give your account access \
         for good, and corelane refuses to use a folder that lets in anyone but administrators.",
        log.display()
    )
}

/// What a report from the engine makes of the status; `None` when it
/// leaves it as it is.
#[cfg(windows)]
#[must_use]
pub fn after(report: &corelane_core::run::Report) -> Option<Status> {
    use corelane_core::run::Report;

    match report {
        Report::Ready { .. } | Report::Resumed => Some(Status::Running),
        Report::Paused => Some(Status::Paused),
        Report::Roster(_) | Report::Reasserted(_) => None,
        Report::DamagedJournal(_) | Report::LostReports | Report::Reloaded | Report::Notice(_) => {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stopped() -> Status {
        Status::Stopped("something went wrong".to_owned())
    }

    fn every_status() -> [Status; 4] {
        [Status::Starting, Status::Running, Status::Paused, stopped()]
    }

    fn plain_menu(status: &Status) -> Vec<Entry> {
        menu(status, &[], &Choice::default(), Some(true))
    }

    fn items(status: &Status) -> Vec<Action> {
        plain_menu(status)
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item(action) => Some(action),
                _ => None,
            })
            .collect()
    }

    /// Everything the board has to do with notifications just now. It is
    /// never much: more than a handful means it does not come to rest.
    fn steps(board: &mut Board) -> Vec<Step> {
        let steps: Vec<Step> = std::iter::from_fn(|| board.step()).take(8).collect();
        assert!(steps.len() <= 3, "{steps:?}");
        steps
    }

    fn tell_stopped(why: &str) -> Step {
        Step::Tell(Notice::Stopped(why.to_owned()))
    }

    fn tell_note(text: &str) -> Step {
        Step::Tell(Notice::Note(text.to_owned()))
    }

    #[test]
    fn a_reason_somebody_sees_is_not_told_but_the_next_one_is() {
        let mut board = Board::new();
        board.set(stopped());
        board.hush();
        assert_eq!(steps(&mut board), []);
        // Nor when the icon is made anew.
        board.unsent();
        assert_eq!(steps(&mut board), []);
        board.set(stopped());
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);
    }

    #[test]
    fn that_it_stopped_is_told_once_each_time() {
        let mut board = Board::new();
        assert_eq!(board.status(), &Status::Starting);
        assert_eq!(steps(&mut board), []);

        board.set(Status::Running);
        board.set(Status::Paused);
        assert_eq!(steps(&mut board), []);

        board.set(stopped());
        assert_eq!(board.status(), &stopped());
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);
        assert_eq!(steps(&mut board), []);
        // Still stopped, and nothing new about it.
        assert_eq!(board.status(), &stopped());
    }

    #[test]
    fn a_start_that_fails_at_once_is_not_missed() {
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);

        // Nobody looked in between: all there is to see is "stopped", as
        // before. The reason that was handed on is taken back, and the
        // new one told.
        board.set(Status::Starting);
        board.set(Status::Stopped("it went wrong again".to_owned()));
        assert_eq!(
            steps(&mut board),
            [Step::Withdraw, tell_stopped("it went wrong again")]
        );
        assert_eq!(steps(&mut board), []);

        // The same reason twice is two things that happened.
        board.set(Status::Starting);
        board.set(Status::Stopped("it went wrong again".to_owned()));
        assert_eq!(
            steps(&mut board),
            [Step::Withdraw, tell_stopped("it went wrong again")]
        );
    }

    #[test]
    fn a_reason_that_gave_way_to_another_is_taken_back_even_if_that_was_never_told() {
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        // It fails for another reason, and then works, and nobody looked
        // in between.
        board.set(Status::Starting);
        board.set(Status::Stopped("another reason".to_owned()));
        board.set(Status::Starting);
        board.set(Status::Running);
        assert_eq!(steps(&mut board), [Step::Withdraw]);
        assert_eq!(steps(&mut board), []);
    }

    #[test]
    fn what_a_lost_icon_was_handed_is_handed_on_again() {
        let mut board = Board::new();
        board.set(stopped());
        assert_eq!(steps(&mut board).len(), 1);
        // The icon may be there after all, so what it had is taken back
        // before it is said again.
        board.unsent();
        assert_eq!(
            steps(&mut board),
            [Step::Withdraw, tell_stopped("something went wrong")]
        );

        // And again, for as long as it is why corelane is not running.
        board.unsent();
        assert_eq!(
            steps(&mut board),
            [Step::Withdraw, tell_stopped("something went wrong")]
        );

        // Before there was an icon to hand it to, nothing was handed on,
        // and losing one changes nothing.
        let mut board = Board::new();
        board.set(stopped());
        board.unsent();
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);
    }

    #[test]
    fn nothing_is_told_again_that_is_no_longer_so() {
        // Newer news takes the place of what was handed on.
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Stopped("newer".to_owned()));
        board.unsent();
        assert_eq!(steps(&mut board), [Step::Withdraw, tell_stopped("newer")]);
        assert_eq!(steps(&mut board), []);

        // What was handed on before corelane got going again is not told
        // to the next icon; it is only taken back.
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Starting);
        board.set(Status::Running);
        board.unsent();
        assert_eq!(steps(&mut board), [Step::Withdraw]);

        // Nor while corelane is trying again.
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Starting);
        board.unsent();
        assert_eq!(steps(&mut board), [Step::Withdraw]);
        // If that try fails for the same reason, it is said anew.
        board.set(stopped());
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);

        // What nobody had taken yet when corelane got going is dropped.
        let mut board = Board::new();
        board.set(stopped());
        board.set(Status::Starting);
        board.set(Status::Running);
        assert_eq!(steps(&mut board), []);
    }

    #[test]
    fn what_was_handed_on_is_taken_back_when_corelane_gets_going() {
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Starting);
        assert_eq!(steps(&mut board), []);
        board.set(Status::Running);
        assert_eq!(steps(&mut board), [Step::Withdraw]);
        assert_eq!(steps(&mut board), []);

        // Nothing is taken back that was never handed on.
        let mut board = Board::new();
        board.set(stopped());
        board.set(Status::Running);
        assert_eq!(steps(&mut board), []);

        // A note that was handed on is not what is taken back.
        let mut board = Board::new();
        board.set(Status::Running);
        board.note("a note".to_owned());
        let _ = steps(&mut board);
        board.set(Status::Paused);
        assert_eq!(steps(&mut board), []);
    }

    #[test]
    fn taking_back_that_failed_is_tried_again() {
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Running);
        // The icon would not take it, and is taken for lost. It turns out
        // to be there: what it holds is still to be taken back.
        let step = board.step().unwrap();
        assert_eq!(step, Step::Withdraw);
        board.failed(&step);
        board.unsent();
        assert_eq!(steps(&mut board), [Step::Withdraw]);
        assert_eq!(steps(&mut board), []);

        // Telling that failed is told again, after what the icon may
        // hold is taken back.
        let mut board = Board::new();
        board.set(stopped());
        let step = board.step().unwrap();
        board.failed(&step);
        board.unsent();
        assert_eq!(
            steps(&mut board),
            [Step::Withdraw, tell_stopped("something went wrong")]
        );

        // A note that failed is let go.
        let mut board = Board::new();
        board.set(Status::Running);
        board.note("a note".to_owned());
        let step = board.step().unwrap();
        board.failed(&step);
        board.unsent();
        assert_eq!(steps(&mut board), []);
    }

    #[test]
    fn taking_back_comes_before_anything_new() {
        // A note right after corelane got going again.
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Running);
        board.note("a note".to_owned());
        assert_eq!(steps(&mut board), [Step::Withdraw, tell_note("a note")]);

        // A stop that follows: the old one is taken back, the new one
        // told.
        let mut board = Board::new();
        board.set(stopped());
        let _ = steps(&mut board);
        board.set(Status::Running);
        board.set(Status::Stopped("again".to_owned()));
        assert_eq!(steps(&mut board), [Step::Withdraw, tell_stopped("again")]);
        // And the new one is what is handed on again.
        board.unsent();
        assert_eq!(steps(&mut board), [Step::Withdraw, tell_stopped("again")]);
    }

    #[test]
    fn what_is_untold_while_starting_stays_to_be_told() {
        let mut board = Board::new();
        board.set(stopped());
        // Start was chosen before there was an icon to say it with.
        board.set(Status::Starting);
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);
    }

    #[test]
    fn a_note_is_handed_on_once_and_gives_way_to_a_stop() {
        let mut board = Board::new();
        board.set(Status::Running);
        board.note("first".to_owned());
        board.note("second".to_owned());
        assert_eq!(steps(&mut board), [tell_note("second")]);
        assert_eq!(steps(&mut board), []);

        // That corelane stopped is said, and the note that waited is not.
        board.note("a note".to_owned());
        board.set(stopped());
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);
        assert_eq!(steps(&mut board), []);

        // A note is not told again when the icon is lost.
        let mut board = Board::new();
        board.set(Status::Running);
        board.note("a note".to_owned());
        let _ = steps(&mut board);
        board.unsent();
        assert_eq!(steps(&mut board), []);
    }

    #[test]
    fn notes_do_not_stand_for_the_stop_behind_them() {
        let mut board = Board::new();
        board.set(Status::Running);
        // Many hotkeys could not do what they are for; then corelane
        // stopped, and the taskbar went before anything was shown.
        for number in 0..100 {
            board.note(format!("note {number}"));
            let _ = steps(&mut board);
        }
        board.set(stopped());
        assert_eq!(steps(&mut board), [tell_stopped("something went wrong")]);
        board.note("one more".to_owned());
        let _ = steps(&mut board);
        board.unsent();
        assert_eq!(
            steps(&mut board),
            [Step::Withdraw, tell_stopped("something went wrong")]
        );
    }

    #[test]
    fn whatever_happens_the_board_comes_to_rest_and_says_what_is_so() {
        // Every sequence of five things that can happen, with the board
        // emptied at the end: the icon then holds the reason corelane is
        // stopped for, and nothing when corelane is at work.
        #[derive(Clone, Copy, Debug)]
        enum Event {
            Stop(&'static str),
            Starting,
            Running,
            Paused,
            Note,
            /// The icon is taken for lost and is still there, with what it
            /// holds.
            TakenForLost,
            /// The icon is gone, and what it held with it.
            Lost,
            /// Everything the board has to do is done.
            Look,
            /// The first thing the board has to do fails, and the icon is
            /// taken for lost.
            FailedLook,
        }
        const EVENTS: [Event; 10] = [
            Event::Stop("a"),
            Event::Stop("b"),
            Event::Starting,
            Event::Running,
            Event::Paused,
            Event::Note,
            Event::TakenForLost,
            Event::Lost,
            Event::Look,
            Event::FailedLook,
        ];

        /// Does what the board asks, as Windows would: `on_icon` is the
        /// stop notification the icon holds.
        fn look(board: &mut Board, on_icon: &mut Option<String>) {
            for step in steps(board) {
                match step {
                    Step::Withdraw => *on_icon = None,
                    Step::Tell(Notice::Stopped(why)) => *on_icon = Some(why),
                    Step::Tell(Notice::Note(_)) => {}
                }
            }
        }

        let mut sequence = [0usize; 5];
        let mut sequences = 0;
        loop {
            sequences += 1;
            let events = sequence.map(|index| EVENTS[index]);
            let mut board = Board::new();
            let mut on_icon: Option<String> = None;
            for event in events {
                match event {
                    Event::Stop(why) => board.set(Status::Stopped(why.to_owned())),
                    Event::Starting => board.set(Status::Starting),
                    Event::Running => board.set(Status::Running),
                    Event::Paused => board.set(Status::Paused),
                    Event::Note => board.note("a note".to_owned()),
                    Event::TakenForLost => board.unsent(),
                    Event::Lost => {
                        on_icon = None;
                        board.unsent();
                    }
                    Event::Look => look(&mut board, &mut on_icon),
                    Event::FailedLook => {
                        if let Some(step) = board.step() {
                            board.failed(&step);
                            board.unsent();
                        }
                    }
                }
            }
            look(&mut board, &mut on_icon);
            assert_eq!(steps(&mut board), [], "{events:?}");
            match board.status() {
                Status::Stopped(why) => assert_eq!(on_icon.as_ref(), Some(why), "{events:?}"),
                Status::Running | Status::Paused => assert_eq!(on_icon, None, "{events:?}"),
                // It may hold the reason it stopped for before, or
                // nothing.
                Status::Starting => {}
            }

            // The next sequence, counting up from the right.
            let Some(place) = sequence.iter().rposition(|index| index + 1 < EVENTS.len()) else {
                break;
            };
            sequence[place] += 1;
            sequence[place + 1..].fill(0);
        }
        assert_eq!(sequences, 100_000);
    }

    #[test]
    fn what_is_asked_for_in_a_flood_is_done_once_in_a_while() {
        let apart = Duration::from_secs(2);
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);

        // The first time at once, and then not for a while, however often
        // it is asked for.
        let mut throttle = Throttle::new(apart);
        assert!(throttle.admit(at(0)));
        let admitted = (1..2000).filter(|millis| throttle.admit(at(*millis)));
        assert_eq!(admitted.count(), 0);
        // Once the while is over, once more, counted from then.
        assert!(throttle.admit(at(2000)));
        assert!(!throttle.admit(at(3999)));
        assert!(throttle.admit(at(4000)));

        // A flood that goes on, ten to the millisecond for ten seconds:
        // five times, not a hundred thousand.
        let mut throttle = Throttle::new(apart);
        let admitted = (0..100_000u64)
            .filter(|tenths| throttle.admit(start + Duration::from_micros(tenths * 100)));
        assert_eq!(admitted.count(), 5);

        // What is asked for now and then is done each time.
        let mut throttle = Throttle::new(apart);
        assert!(
            [0, 2500, 9000, 11_000]
                .into_iter()
                .all(|millis| throttle.admit(at(millis)))
        );

        // A time before the last one is not far enough from it.
        let mut throttle = Throttle::new(apart);
        assert!(throttle.admit(at(5000)));
        assert!(!throttle.admit(at(1000)));
    }

    #[test]
    fn leaving_with_something_not_put_back_is_a_failure_that_was_said_already() {
        assert_eq!(Parting::ended(true), Parting::Ended);
        assert!(!Parting::ended(true).is_failure());
        let parting = Parting::ended(false);
        assert_eq!(parting, Parting::NotAllBack);
        assert!(parting.is_failure());
        // Whoever served said what stays on record; it is not said twice.
        assert_eq!(parting.last_words(), None);
    }

    #[test]
    fn leaving_that_gave_up_waiting_is_a_failure_and_says_only_what_is_known() {
        assert!(!Parting::Ended.is_failure());
        assert_eq!(Parting::Ended.last_words(), None);

        assert!(Parting::Unfinished.is_failure());
        let words = Parting::Unfinished.last_words().unwrap();
        assert_eq!(
            words,
            "corelane did not stop in time. What it had changed may still be in place: start \
             corelane again, or run `corelane reset`, to put it back."
        );
        // Nobody heard whether what was changed is on record.
        assert!(!words.contains("on record"));
    }

    /// Hands out each key combination to one purpose at a time, as
    /// Windows does, and refuses the ones something else has.
    #[derive(Default)]
    struct Fake {
        held: Vec<(Press, Hotkey)>,
        taken_by_others: Vec<Hotkey>,
    }

    impl Registrar for Fake {
        fn release(&mut self, press: Press) {
            self.held.retain(|(held, _)| *held != press);
        }

        fn claim(&mut self, press: Press, hotkey: Hotkey) -> bool {
            let free = !self.taken_by_others.contains(&hotkey)
                && self.held.iter().all(|(_, held)| *held != hotkey);
            if free {
                self.held.push((press, hotkey));
            }
            free
        }
    }

    #[test]
    fn hotkeys_take_the_place_of_those_that_were_had() {
        let mut windows = Fake::default();
        let first = keys(Some("Ctrl+Alt+F9"), Some("Ctrl+Alt+F10"));
        assert_eq!(rebind(&first, &mut windows), (first, vec![]));

        // The two change places: each is free by the time it is asked for.
        let swapped = keys(Some("Ctrl+Alt+F10"), Some("Ctrl+Alt+F9"));
        assert_eq!(rebind(&swapped, &mut windows), (swapped, vec![]));

        // One moves to the other purpose, which had another.
        let moved = keys(Some("Ctrl+Alt+F9"), None);
        assert_eq!(rebind(&moved, &mut windows), (moved, vec![]));
        assert_eq!(windows.held.len(), 1);

        // None are asked for: all are given back.
        let none = keys(None, None);
        assert_eq!(rebind(&none, &mut windows), (none, vec![]));
        assert_eq!(windows.held.len(), 0);
    }

    #[test]
    fn a_hotkey_something_else_has_is_left_out_and_the_other_is_had() {
        let mut windows = Fake::default();
        let f9: Hotkey = "Ctrl+Alt+F9".parse().unwrap();
        let f10: Hotkey = "Ctrl+Alt+F10".parse().unwrap();
        windows.taken_by_others.push(f9);

        let asked = keys(Some("Ctrl+Alt+F9"), Some("Ctrl+Alt+F10"));
        assert_eq!(
            rebind(&asked, &mut windows),
            (keys(None, Some("Ctrl+Alt+F10")), vec![f9])
        );

        windows.taken_by_others.push(f10);
        assert_eq!(
            rebind(&asked, &mut windows),
            (keys(None, None), vec![f9, f10])
        );
        assert_eq!(windows.held.len(), 0);

        // Once they are free, asking again gets them.
        windows.taken_by_others.clear();
        assert_eq!(rebind(&asked, &mut windows), (asked, vec![]));
    }

    #[test]
    fn hotkeys_are_given_back_when_corelane_stops_and_had_again_when_it_starts() {
        let mut windows = Fake::default();
        let asked = keys(Some("Ctrl+Alt+F9"), Some("Ctrl+Alt+F10"));
        let (bound, _) = rebind(&asked, &mut windows);

        // They stay for as long as something is served.
        for status in [Status::Starting, Status::Running, Status::Paused] {
            assert_eq!(held_in(&status, bound, &mut windows), asked, "{status:?}");
            assert_eq!(windows.held.len(), 2, "{status:?}");
        }

        // Once nothing is, Windows has them back, for any program to have.
        let bound = held_in(&stopped(), bound, &mut windows);
        assert_eq!(bound, Hotkeys::default());
        assert_eq!(windows.held.len(), 0);
        let other = keys(Some("Ctrl+Alt+F9"), None).pause.unwrap();
        assert!(windows.claim(Press::Pause, other));
        windows.release(Press::Pause);

        // Still stopped: there is nothing more to give back.
        assert_eq!(held_in(&stopped(), bound, &mut windows), Hotkeys::default());

        // corelane is started again, and has them again.
        assert_eq!(rebind(&asked, &mut windows), (asked, vec![]));
        assert_eq!(windows.held.len(), 2);
    }

    #[test]
    fn only_the_hotkeys_that_were_given_are_given_back() {
        let mut windows = Fake::default();
        let f9: Hotkey = "Ctrl+Alt+F9".parse().unwrap();
        windows.taken_by_others.push(f9);
        let asked = keys(Some("Ctrl+Alt+F9"), Some("Ctrl+Alt+F10"));
        let (bound, refused) = rebind(&asked, &mut windows);
        assert_eq!(refused, [f9]);

        assert_eq!(held_in(&stopped(), bound, &mut windows), Hotkeys::default());
        assert_eq!(windows.held.len(), 0);
        // What another program has, it still has.
        assert_eq!(windows.taken_by_others, [f9]);
    }

    fn keys(pause: Option<&str>, reload: Option<&str>) -> Hotkeys {
        let mut keys = Hotkeys::default();
        keys.pause = pause.map(|text| text.parse().unwrap());
        keys.reload = reload.map(|text| text.parse().unwrap());
        keys
    }

    #[test]
    fn every_hotkey_has_a_number_of_its_own() {
        assert_eq!(Press::from_id(Press::Pause.id()), Some(Press::Pause));
        assert_eq!(Press::from_id(Press::Reload.id()), Some(Press::Reload));
        assert_ne!(Press::Pause.id(), Press::Reload.id());
        assert_eq!(Press::from_id(0), None);
        assert_eq!(Press::from_id(3), None);
    }

    #[test]
    fn the_pause_hotkey_pauses_and_goes_on() {
        assert_eq!(Press::Pause.action(&Status::Running), Some(Action::Pause));
        assert_eq!(Press::Pause.action(&Status::Starting), Some(Action::Pause));
        assert_eq!(Press::Pause.action(&Status::Paused), Some(Action::Resume));
        assert_eq!(Press::Pause.action(&stopped()), None);
    }

    #[test]
    fn the_reload_hotkey_reads_again_while_there_is_someone_to_tell() {
        assert_eq!(Press::Reload.action(&Status::Running), Some(Action::Reload));
        assert_eq!(Press::Reload.action(&Status::Paused), Some(Action::Reload));
        assert_eq!(
            Press::Reload.action(&Status::Starting),
            Some(Action::Reload)
        );
        assert_eq!(Press::Reload.action(&stopped()), None);
    }

    #[test]
    fn menu_items_show_the_hotkey_that_does_the_same() {
        let both = keys(Some("ctrl+alt+f9"), Some("Ctrl+Alt+F10"));
        assert_eq!(label(Action::Pause, &both), "&Pause\tCtrl+Alt+F9");
        assert_eq!(label(Action::Resume, &both), "&Resume\tCtrl+Alt+F9");
        assert_eq!(
            label(Action::Reload, &both),
            "Re&load configuration\tCtrl+Alt+F10"
        );
        assert_eq!(label(Action::Exit, &both), "E&xit");
        assert_eq!(label(Action::Start, &both), "&Start");

        let none = keys(None, None);
        assert_eq!(label(Action::Pause, &none), "&Pause");
        let one = keys(None, Some("F13"));
        assert_eq!(label(Action::Pause, &one), "&Pause");
        assert_eq!(label(Action::Reload, &one), "Re&load configuration\tF13");
    }

    #[test]
    fn the_menu_of_a_display_has_all_it_can_show() {
        let mut turned = Turned::default();
        turned.show(View::Title(Called::File));
        turned.show(View::Minute);
        let shown = |part| -> Vec<_> {
            views(part, turned, "Salt & Pepper", "salt.exe")
                .into_iter()
                .map(|entry| match entry {
                    Entry::View { label, worn, .. } => (label, worn),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let expected = |all: &[(&str, bool)]| -> Vec<_> {
            let all = all.iter();
            all.map(|(label, worn)| ((*label).to_owned(), *worn))
                .collect()
        };
        assert_eq!(
            shown(Part::Digits),
            expected(&[("Processor &load", true), ("&Running time", false)])
        );
        assert_eq!(
            shown(Part::Chart),
            expected(&[("Cores &now", false), ("Last &minute", true)])
        );
        assert_eq!(
            shown(Part::Words),
            expected(&[
                ("What the &title is", true),
                ("&Busiest in the background", false)
            ])
        );
        // Both names in full.
        assert_eq!(
            shown(Part::Title),
            expected(&[
                ("&Name\tSalt && Pepper", false),
                ("&Process\tsalt.exe", true),
                ("&Both", false)
            ])
        );
    }

    #[test]
    fn every_action_has_a_number_of_its_own() {
        for (index, action) in Action::ALL.into_iter().enumerate() {
            assert_eq!(usize::try_from(action.id()).unwrap(), index + 1);
            assert_eq!(Action::from_id(action.id()), Some(action));
            let chosen = Chosen::Action(action);
            assert_eq!(Chosen::from_id(chosen.id()), Some(chosen));
        }
        for at in [0, 1, 200] {
            let chosen = Chosen::Skin(at);
            assert_eq!(Chosen::from_id(chosen.id()), Some(chosen));
        }
        let ids = View::ALL.map(|view| {
            let chosen = Chosen::View(view);
            assert_eq!(Chosen::from_id(chosen.id()), Some(chosen));
            chosen.id()
        });
        assert_eq!(ids, [90, 91, 92, 93, 94, 95, 96, 97, 98]);
        assert_eq!(Chosen::from_id(99), None);
        assert_eq!(Chosen::from_id(0), None);
        assert_eq!(Action::from_id(0), None);
        assert_eq!(Action::from_id(12), None);
    }

    #[test]
    fn the_menu_begins_with_what_corelane_is_doing() {
        let version = env!("CARGO_PKG_VERSION");
        for (status, word) in
            every_status()
                .into_iter()
                .zip(["starting", "running", "paused", "not running"])
        {
            assert_eq!(
                plain_menu(&status)[..2],
                [
                    Entry::Title(format!("corelane {version}: {word}")),
                    Entry::Separator
                ]
            );
        }
    }

    #[test]
    fn the_menu_offers_what_makes_sense_now() {
        use Action::{Activity, Edit, Exit, Pause, Reload, Resume, Start, Why};

        assert_eq!(
            items(&Status::Starting),
            [Pause, Reload, Edit, Activity, Exit]
        );
        assert_eq!(
            items(&Status::Running),
            [Pause, Reload, Edit, Activity, Exit]
        );
        assert_eq!(
            items(&Status::Paused),
            [Resume, Reload, Edit, Activity, Exit]
        );
        assert_eq!(items(&stopped()), [Start, Why, Edit, Activity, Exit]);
    }

    #[test]
    fn every_item_of_a_menu_has_a_letter_of_its_own() {
        fn check(menu: &[Entry]) {
            let mut letters = Vec::new();
            for entry in menu {
                let label = match entry {
                    Entry::Item(action) => action.label(),
                    Entry::LargeLetters(_) => Action::LargeLetters.label(),
                    Entry::More(label, inner) => {
                        check(inner);
                        label
                    }
                    _ => continue,
                };
                let (_, rest) = label.split_once('&').unwrap();
                letters.push(rest.chars().next().unwrap().to_ascii_lowercase());
            }
            let count = letters.len();
            letters.sort_unstable();
            letters.dedup();
            assert_eq!(letters.len(), count, "{menu:?}");
        }
        for status in every_status() {
            check(&plain_menu(&status));
        }
    }

    #[test]
    fn the_skins_are_behind_one_item_with_a_mark_at_the_one_in_use() {
        let skins = ["classic", "Salt & Pepper"].map(|id| Choice::from_id(id).unwrap());
        for (worn, marks) in [(&skins[1], [false, true]), (&Choice::default(), [false; 2])] {
            let menu = menu(&Status::Running, &skins, worn, Some(true));
            let more = menu.iter().find_map(|entry| match entry {
                Entry::More(_, inner) => Some(inner),
                _ => None,
            });
            let skin = |at, name: &str, worn| Entry::Skin {
                at,
                name: name.into(),
                worn,
            };
            assert_eq!(
                more.unwrap()[..4],
                [
                    skin(0, "Classic", marks[0]),
                    skin(1, "Salt && Pepper", marks[1]),
                    Entry::Separator,
                    Entry::LargeLetters(Some(true)),
                ]
            );
        }
    }

    #[test]
    fn leaving_is_always_last_and_set_apart() {
        for status in every_status() {
            let menu = plain_menu(&status);
            assert_eq!(
                menu[menu.len() - 2..],
                [Entry::Separator, Entry::Item(Action::Exit)]
            );
        }
    }

    #[test]
    fn the_tooltip_says_what_corelane_is_doing() {
        assert_eq!(tooltip(&Status::Starting), "corelane: starting");
        assert_eq!(tooltip(&Status::Running), "corelane: running");
        assert_eq!(
            tooltip(&Status::Paused),
            "corelane: paused, nothing is placed"
        );
        assert_eq!(tooltip(&stopped()), "corelane: not running");
    }

    #[test]
    fn each_kind_of_status_has_a_look_of_its_own() {
        assert_eq!(Glyph::of(&Status::Starting), Glyph::Lanes);
        assert_eq!(Glyph::of(&Status::Running), Glyph::Lanes);
        assert_eq!(Glyph::of(&Status::Paused), Glyph::Pause);
        assert_eq!(Glyph::of(&stopped()), Glyph::Stop);
    }

    #[test]
    fn a_long_text_is_cut_to_its_first_lines() {
        assert_eq!(brief("one\ntwo\n", 2), "one\ntwo");
        assert_eq!(brief("one\ntwo\nthree\n", 3), "one\ntwo\nthree");
        assert_eq!(
            brief("one\ntwo\nthree\n", 2),
            "one\ntwo\n(1 more line is in the log)"
        );
        assert_eq!(
            brief("one\ntwo\nthree\nfour\n", 1),
            "one\n(3 more lines are in the log)"
        );
        assert_eq!(brief("", 3), "");
    }

    #[test]
    fn the_whole_log_is_read_with_rights_not_by_opening_its_folder() {
        let log = Path::new("data").join("log.txt");
        let hint = reading_the_log(&log);
        // A way that is safe, with the file named in full so that nobody
        // has to go looking for it.
        assert!(hint.starts_with("To read the whole log, run this in an elevated terminal:\n\n"));
        assert!(hint.contains(&format!("\nnotepad \"{}\"\n", log.display())));
        // And the way that is not, with what comes of it.
        assert!(hint.contains("Do not open its folder in File Explorer"));
        assert!(
            hint.ends_with(
                "corelane refuses to use a folder that lets in anyone but administrators."
            )
        );
        // It does not send anyone to the folder to read the file there,
        // as it used to.
        assert!(!hint.contains("Reading it takes administrator rights"));
    }

    #[cfg(windows)]
    #[test]
    fn reports_move_the_status_along() {
        use corelane_core::engine::Notice;
        use corelane_core::run::Report;

        assert_eq!(
            after(&Report::Ready { processes: 3 }),
            Some(Status::Running)
        );
        assert_eq!(after(&Report::Paused), Some(Status::Paused));
        assert_eq!(after(&Report::Resumed), Some(Status::Running));
        assert_eq!(after(&Report::Reloaded), None);
        assert_eq!(after(&Report::LostReports), None);
        assert_eq!(after(&Report::Notice(Notice::BackgroundOn)), None);
    }
}
