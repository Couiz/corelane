//! What the notification area shows, worked out from what corelane is
//! doing. Nothing here touches Windows, so all of it can be tested.

use corelane_core::config::{Hotkey, Hotkeys};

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

/// The status, and what is still to be told about it.
///
/// Whoever shows the status may look late, and then sees only where things
/// ended up: a start that failed at once looks like nothing happened. What
/// must not be missed that way, that corelane stopped and why, is kept
/// here until it is known to have been shown.
///
/// Showing it is not one step. It is handed to Windows, which may show it
/// later or, if the taskbar goes first, never. So what was handed on is
/// remembered until Windows says it was shown, and is told again if the
/// icon it was handed to is lost while it is still true.
#[derive(Debug)]
pub struct Board {
    status: Status,
    /// Why corelane stopped, not handed on yet.
    news: Option<String>,
    /// The same, handed on and not known to have been shown.
    sent: Option<String>,
    /// Whether what was handed on is to be taken back: it is no longer
    /// so, and may not have been shown yet.
    withdrawn: bool,
}

impl Board {
    /// A board that says corelane is starting.
    #[must_use]
    pub fn new() -> Self {
        Self {
            status: Status::Starting,
            news: None,
            sent: None,
            withdrawn: false,
        }
    }

    /// What corelane is doing.
    #[must_use]
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Changes the status. That it stopped is news each time it happens,
    /// and the latest takes the place of what was not shown yet. Once
    /// corelane is at work again, there is nothing left to tell, and what
    /// is on its way to being shown is to be taken back.
    pub fn set(&mut self, status: Status) {
        match &status {
            Status::Stopped(why) => {
                self.news = Some(why.clone());
                self.sent = None;
            }
            Status::Running | Status::Paused => {
                self.news = None;
                if self.sent.take().is_some() {
                    self.withdrawn = true;
                }
            }
            // It may yet fail, and what was to be told stays true till
            // then.
            Status::Starting => {}
        }
        self.status = status;
    }

    /// Why corelane stopped, if that was not handed on yet, to hand it on
    /// now.
    pub fn take_news(&mut self) -> Option<String> {
        let news = self.news.take()?;
        self.sent = Some(news.clone());
        // Handing this on puts it in the place of whatever went before.
        self.withdrawn = false;
        Some(news)
    }

    /// Whether what was handed on is to be taken back. Asked once.
    pub fn take_withdrawn(&mut self) -> bool {
        std::mem::take(&mut self.withdrawn)
    }

    /// What was handed on has been shown.
    pub fn shown(&mut self) {
        self.sent = None;
    }

    /// What was handed on may never be shown: the icon it went to is
    /// gone, or would not take it. It is told again, unless there is newer
    /// or it is no longer why corelane is not running.
    pub fn unsent(&mut self) {
        let Some(sent) = self.sent.take() else {
            return;
        };
        let still_true = matches!(&self.status, Status::Stopped(why) if *why == sent);
        if self.news.is_none() && still_true {
            self.news = Some(sent);
        }
    }
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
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
    /// Show the last lines of the log.
    Activity,
    /// Put everything back and leave.
    Exit,
}

impl Action {
    /// Every action, in the order of their numbers.
    const ALL: [Self; 8] = [
        Self::Pause,
        Self::Resume,
        Self::Start,
        Self::Reload,
        Self::Why,
        Self::Edit,
        Self::Activity,
        Self::Exit,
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
            // nobody to hand a configuration to.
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
        Action::Start | Action::Why | Action::Edit | Action::Activity | Action::Exit => None,
    };
    match press.and_then(|press| press.key(keys)) {
        // What follows a tab is shown at the right edge of the menu.
        Some(hotkey) => format!("{}\t{hotkey}", action.label()),
        None => action.label().to_owned(),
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

/// The menu for a status, top to bottom.
#[must_use]
pub fn menu(status: &Status) -> Vec<Entry> {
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

/// What a report from the engine makes of the status; `None` when it
/// leaves it as it is.
#[cfg(windows)]
#[must_use]
pub fn after(report: &corelane_core::run::Report) -> Option<Status> {
    use corelane_core::run::Report;

    match report {
        Report::Ready { .. } | Report::Resumed => Some(Status::Running),
        Report::Paused => Some(Status::Paused),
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

    fn items(status: &Status) -> Vec<Action> {
        menu(status)
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item(action) => Some(action),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn that_it_stopped_is_told_once_each_time() {
        let mut board = Board::new();
        assert_eq!(board.status(), &Status::Starting);
        assert_eq!(board.take_news(), None);

        board.set(Status::Running);
        board.set(Status::Paused);
        assert_eq!(board.take_news(), None);

        board.set(stopped());
        assert_eq!(board.status(), &stopped());
        assert_eq!(board.take_news().as_deref(), Some("something went wrong"));
        assert_eq!(board.take_news(), None);
        board.shown();
        assert_eq!(board.take_news(), None);
        // Still stopped, and nothing new about it.
        assert_eq!(board.status(), &stopped());
    }

    #[test]
    fn a_start_that_fails_at_once_is_not_missed() {
        let mut board = Board::new();
        board.set(stopped());
        let _ = board.take_news();
        board.shown();

        // Nobody looked in between: all there is to see is "stopped", as
        // before.
        board.set(Status::Starting);
        board.set(Status::Stopped("it went wrong again".to_owned()));
        assert_eq!(board.take_news().as_deref(), Some("it went wrong again"));
    }

    #[test]
    fn what_was_handed_on_and_not_shown_is_told_again() {
        let mut board = Board::new();
        board.set(stopped());
        assert!(board.take_news().is_some());
        // The icon went before Windows said it had shown anything.
        board.unsent();
        assert_eq!(board.take_news().as_deref(), Some("something went wrong"));

        // And again, for as long as it is not shown.
        board.unsent();
        assert_eq!(board.take_news().as_deref(), Some("something went wrong"));

        // Once it was shown, losing the icon tells nothing again.
        board.shown();
        board.unsent();
        assert_eq!(board.take_news(), None);
    }

    #[test]
    fn nothing_is_told_again_that_is_no_longer_so() {
        // Newer news takes the place of what was on its way.
        let mut board = Board::new();
        board.set(stopped());
        let _ = board.take_news();
        board.set(Status::Stopped("newer".to_owned()));
        board.unsent();
        assert_eq!(board.take_news().as_deref(), Some("newer"));
        assert_eq!(board.take_news(), None);

        // What was on its way when corelane got going again is dropped.
        let mut board = Board::new();
        board.set(stopped());
        let _ = board.take_news();
        board.set(Status::Starting);
        board.set(Status::Running);
        board.unsent();
        assert_eq!(board.take_news(), None);

        // So is what nobody had taken yet.
        let mut board = Board::new();
        board.set(stopped());
        board.set(Status::Starting);
        board.set(Status::Running);
        assert_eq!(board.take_news(), None);
    }

    #[test]
    fn what_is_on_its_way_when_corelane_gets_going_is_taken_back() {
        let mut board = Board::new();
        board.set(stopped());
        assert!(!board.take_withdrawn());
        let _ = board.take_news();
        board.set(Status::Starting);
        assert!(!board.take_withdrawn());
        board.set(Status::Running);
        assert!(board.take_withdrawn());
        assert!(!board.take_withdrawn());

        // Nothing is taken back that was shown, or never handed on.
        let mut board = Board::new();
        board.set(stopped());
        let _ = board.take_news();
        board.shown();
        board.set(Status::Running);
        assert!(!board.take_withdrawn());

        let mut board = Board::new();
        board.set(stopped());
        board.set(Status::Running);
        assert!(!board.take_withdrawn());

        // A stop that follows is told in place of what was to be taken
        // back.
        let mut board = Board::new();
        board.set(stopped());
        let _ = board.take_news();
        board.set(Status::Running);
        board.set(Status::Stopped("again".to_owned()));
        assert_eq!(board.take_news().as_deref(), Some("again"));
        assert!(!board.take_withdrawn());
    }

    #[test]
    fn what_is_untold_while_starting_stays_to_be_told() {
        let mut board = Board::new();
        board.set(stopped());
        // Start was chosen before there was an icon to say it with.
        board.set(Status::Starting);
        assert_eq!(board.take_news().as_deref(), Some("something went wrong"));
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
        let both = keys(Some("ctrl+alt+p"), Some("Ctrl+Alt+R"));
        assert_eq!(label(Action::Pause, &both), "&Pause\tCtrl+Alt+P");
        assert_eq!(label(Action::Resume, &both), "&Resume\tCtrl+Alt+P");
        assert_eq!(
            label(Action::Reload, &both),
            "Re&load configuration\tCtrl+Alt+R"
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
    fn every_action_has_a_number_of_its_own() {
        for (index, action) in Action::ALL.into_iter().enumerate() {
            assert_eq!(usize::try_from(action.id()).unwrap(), index + 1);
            assert_eq!(Action::from_id(action.id()), Some(action));
        }
        assert_eq!(Action::from_id(0), None);
        assert_eq!(Action::from_id(9), None);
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
                menu(&status)[..2],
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
        for status in every_status() {
            let mut letters: Vec<char> = items(&status)
                .into_iter()
                .map(|action| {
                    let (_, rest) = action.label().split_once('&').unwrap();
                    rest.chars().next().unwrap().to_ascii_lowercase()
                })
                .collect();
            let count = letters.len();
            letters.sort_unstable();
            letters.dedup();
            assert_eq!(letters.len(), count, "{status:?}");
        }
    }

    #[test]
    fn leaving_is_always_last_and_set_apart() {
        for status in every_status() {
            let menu = menu(&status);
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
