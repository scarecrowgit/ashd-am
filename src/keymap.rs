//! Every key, htop and btop style. Pure: a key press and the current mode in, an
//! [`Action`] out. The app applies actions; the help dialog lists the same keys.

use crate::columns::ColId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    F(u8),
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Escape,
    Backspace,
    Tab,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub key: Key,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// From GPUI's keystroke (`key` is the base key name, `key_char` what it types).
pub fn from_gpui(key: &str, key_char: Option<&str>, shift: bool, ctrl: bool, alt: bool) -> Press {
    let k = match key {
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "home" => Key::Home,
        "end" => Key::End,
        "enter" => Key::Enter,
        "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "space" => Key::Char(' '),
        _ => {
            if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n)) {
                Key::F(n)
            } else {
                let typed = key_char.filter(|c| c.chars().count() == 1 && !ctrl && !alt).and_then(|c| c.chars().next());
                match typed {
                    Some(c) if !c.is_control() => Key::Char(c),
                    _ => {
                        let mut it = key.chars();
                        match (it.next(), it.next()) {
                            (Some(c), None) => Key::Char(if shift { c.to_ascii_uppercase() } else { c }),
                            _ => Key::Other,
                        }
                    }
                }
            }
        }
    };
    Press { key: k, shift, ctrl, alt }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    Kill,
    Setup,
    Help,
    /// The "whose processes" dropdown.
    User,
    /// The order dropdown.
    Sort,
    /// The layout dropdown in the top line.
    Layout,
    /// the interface dropdown under "Network".
    Iface,
    /// The battery view, in place of the whole window (only on a machine with a battery).
    Battery,
}

impl Modal {
    /// A dropdown under its button, not a dialog over a scrim.
    pub fn is_menu(self) -> bool {
        matches!(self, Modal::User | Modal::Sort | Modal::Layout | Modal::Iface)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Main,
    /// Typing into the search line.
    Find,
    Modal(Modal),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailTab {
    Info,
    Files,
    Env,
    Trace,
    Locks,
    Affinity,
    Io,
}

impl DetailTab {
    pub const ALL: [DetailTab; 7] = [DetailTab::Info, DetailTab::Files, DetailTab::Env, DetailTab::Trace, DetailTab::Locks, DetailTab::Affinity, DetailTab::Io];
    pub fn label(self) -> &'static str {
        match self {
            DetailTab::Info => "Info",
            DetailTab::Files => "Files",
            DetailTab::Env => "Env",
            DetailTab::Trace => "Trace",
            DetailTab::Locks => "Locks",
            DetailTab::Affinity => "Cores",
            DetailTab::Io => "Disk",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Box_ {
    Cpu,
    Mem,
    Net,
    Gpu,
    Hist,
    Bat,
    /// loads
    Disk,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    // selection
    MoveSel(i32),
    PageDown,
    PageUp,
    SelFirst,
    SelLast,
    // time
    Cursor(i32),
    WiderRange,
    NarrowerRange,
    Pause,
    // dialogs and prompts
    Help,
    Setup,
    SetupColors,
    Find,
    /// The search line with `!` in it: by pattern.
    FindPattern,
    /// The next match of a search; without one, the next network interface.
    Next,
    SortMenu,
    UserMenu,
    LayoutMenu,
    // one of `settings::LAYOUTS`, the interface dropdown
    Layout(usize),
    IfaceMenu,
    Battery,
    Kill,
    Quit,
    // views
    ToggleTree,
    ToggleThreads,
    ToggleKernel,
    TogglePath,
    SortPrev,
    SortNext,
    SortBy(ColId),
    Invert,
    Expand,
    Collapse,
    ToggleAllFolds,
    ToggleBox(Box_),
    IfaceNext,
    NextScreen,
    PrevScreen,
    ClearFilter,
    Tab(DetailTab),
    // history: every core over time, or all together
    EveryCore,
    // act
    Nice(i32),
    TagMove,
    TagChildren,
    UntagAll,
    Follow,
    // prompt
    PromptChar(char),
    PromptBack,
    PromptDone,
    PromptCancel,
    // modal
    Close,
    ModalMove(i32),
    ModalPick,
    SigDigit(u8),
    SetupTab(i32),
    // signal: the plain words up and down, "Also what it started"
    SigPlain(i32),
    SigDeep,
    // setup: the arrows, a column up or down, press what they are on
    SetupMove(i32, i32),
    SetupShift(i32),
    SetupPress,
}

pub fn action(mode: Mode, p: Press) -> Option<Action> {
    use Action as A;
    if p.ctrl && matches!(p.key, Key::Char('q') | Key::Char('c')) && matches!(mode, Mode::Main) {
        return Some(A::Quit);
    }
    match mode {
        Mode::Find => match p.key {
            Key::Escape => Some(A::PromptCancel),
            Key::Enter => Some(A::PromptDone),
            Key::Backspace => Some(A::PromptBack),
            Key::Down | Key::F(3) => Some(A::MoveSel(1)),
            Key::Up => Some(A::MoveSel(-1)),
            Key::Char(c) if !p.ctrl && !p.alt => Some(A::PromptChar(c)),
            _ => None,
        },
        Mode::Modal(m) => {
            match p.key {
                Key::Escape | Key::F(10) => return Some(A::Close),
                Key::F(1) | Key::Char('q' | '?') if m == Modal::Help => return Some(A::Close),
                Key::F(2) if m == Modal::Setup => return Some(A::Close),
                Key::Char('b' | 'B' | 'q') if m == Modal::Battery => return Some(A::Close),
                _ => {}
            }
            match m {
                Modal::Kill => match p.key {
                    Key::Down => Some(A::SigPlain(1)),
                    Key::Up => Some(A::SigPlain(-1)),
                    Key::Right => Some(A::ModalMove(1)),
                    Key::Left => Some(A::ModalMove(-1)),
                    Key::Char(' ') => Some(A::SigDeep),
                    Key::Char(c) if c.is_ascii_digit() => Some(A::SigDigit(c as u8 - b'0')),
                    Key::Enter => Some(A::ModalPick),
                    _ => None,
                },
                Modal::User | Modal::Sort | Modal::Layout | Modal::Iface => match p.key {
                    Key::Down => Some(A::ModalMove(1)),
                    Key::Up => Some(A::ModalMove(-1)),
                    Key::Enter => Some(A::ModalPick),
                    _ => None,
                },
                Modal::Setup => match p.key {
                    Key::Tab => Some(A::SetupTab(if p.shift { -1 } else { 1 })),
                    Key::Down if p.shift => Some(A::SetupShift(1)),
                    Key::Up if p.shift => Some(A::SetupShift(-1)),
                    Key::Right => Some(A::SetupMove(1, 0)),
                    Key::Left => Some(A::SetupMove(-1, 0)),
                    Key::Down => Some(A::SetupMove(0, 1)),
                    Key::Up => Some(A::SetupMove(0, -1)),
                    Key::Enter | Key::Char(' ') => Some(A::SetupPress),
                    _ => None,
                },
                Modal::Help => None,
                // the arrows scroll
                Modal::Battery => match p.key {
                    Key::Down => Some(A::ModalMove(1)),
                    Key::Up => Some(A::ModalMove(-1)),
                    Key::PageDown => Some(A::ModalMove(10)),
                    Key::PageUp => Some(A::ModalMove(-10)),
                    Key::Home => Some(A::ModalMove(-1000)),
                    Key::End => Some(A::ModalMove(1000)),
                    _ => None,
                },
            }
        }
        Mode::Main => {
            let step = if p.shift { 10 } else { 1 };
            Some(match p.key {
                Key::Down => A::MoveSel(1),
                Key::Up => A::MoveSel(-1),
                Key::PageDown => A::PageDown,
                Key::PageUp => A::PageUp,
                Key::Home => A::SelFirst,
                Key::End => A::SelLast,
                Key::Left => A::Cursor(-step),
                Key::Right => A::Cursor(step),
                Key::Enter => A::Tab(DetailTab::Info),
                Key::Escape => A::ClearFilter,
                Key::Tab if p.shift => A::PrevScreen,
                Key::Tab => A::NextScreen,
                Key::F(1) => A::Help,
                Key::F(2) => A::Setup,
                Key::F(3) | Key::F(4) => A::Find,
                Key::F(5) => A::ToggleTree,
                Key::F(6) => A::SortMenu,
                Key::F(7) => A::Nice(-1),
                Key::F(8) => A::Nice(1),
                Key::F(9) => A::Kill,
                Key::F(10) => A::Quit,
                // Ctrl and a number picks a layout, never a part
                Key::Char(c @ '1'..='4') if p.ctrl => A::Layout(c as usize - '1' as usize),
                Key::Char('0'..='9') if p.ctrl => return None,
                Key::Char(c) => match c {
                    '{' => A::WiderRange,
                    '}' => A::NarrowerRange,
                    '?' => A::Help,
                    'S' | 'o' => A::Setup,
                    'C' => A::SetupColors,
                    '/' | '\\' | 'f' => A::Find,
                    '!' => A::FindPattern,
                    'n' => A::Next,
                    't' => A::ToggleTree,
                    '<' | ',' => A::SortPrev,
                    '>' | '.' => A::SortNext,
                    ']' => A::Nice(-1),
                    '[' => A::Nice(1),
                    'k' => A::Kill,
                    'q' => A::Quit,
                    'h' | 'H' => A::ToggleThreads,
                    'K' => A::ToggleKernel,
                    'p' => A::TogglePath,
                    'P' => A::SortBy(ColId::Cpu),
                    'M' => A::SortBy(ColId::Mem),
                    'T' => A::SortBy(ColId::Time),
                    'i' | 'r' => A::Invert,
                    ' ' => A::TagMove,
                    'c' => A::TagChildren,
                    'U' => A::UntagAll,
                    'F' => A::Follow,
                    'u' => A::UserMenu,
                    'Z' | 'z' => A::Pause,
                    'l' => A::Tab(DetailTab::Files),
                    'e' => A::Tab(DetailTab::Env),
                    's' => A::Tab(DetailTab::Trace),
                    'x' => A::Tab(DetailTab::Locks),
                    'a' => A::Tab(DetailTab::Affinity),
                    'I' => A::Tab(DetailTab::Io),
                    'w' => A::Tab(DetailTab::Info),
                    '+' | '=' => A::Expand,
                    '-' => A::Collapse,
                    '*' => A::ToggleAllFolds,
                    '1' => A::ToggleBox(Box_::Cpu),
                    '2' => A::ToggleBox(Box_::Mem),
                    '3' => A::ToggleBox(Box_::Net),
                    '4' => A::ToggleBox(Box_::Gpu),
                    '5' => A::ToggleBox(Box_::Disk),
                    '6' => A::ToggleBox(Box_::Hist),
                    '7' => A::ToggleBox(Box_::Bat),
                    'b' | 'B' => A::Battery,
                    // history
                    'g' => A::EveryCore,
                    'N' => A::IfaceNext,
                    _ => return None,
                },
                _ => return None,
            })
        }
    }
}

/// Typing a signal number in the kill dialog: the last two digits pick 1–31, else the
/// last digit alone. Returns (new buffer, new signal if any).
pub fn sig_after_digit(buf: &str, d: u8) -> (String, Option<i32>) {
    let mut b = format!("{buf}{d}");
    if b.len() > 2 {
        b = b[b.len() - 2..].to_string();
    }
    let nb: i32 = b.parse().unwrap_or(0);
    let sig = if (1..=31).contains(&nb) {
        Some(nb)
    } else if d >= 1 {
        Some(d as i32)
    } else {
        None
    };
    (b, sig)
}

/// A line of the keys sheet: a capital is the plain key, shifted ones say "Shift+".
pub struct HelpKey {
    pub what: &'static str,
    pub keys: &'static str,
    /// Only on a machine with a battery.
    pub battery: bool,
}

const fn k(what: &'static str, keys: &'static str) -> HelpKey {
    HelpKey { what, keys, battery: false }
}

const fn kb(what: &'static str, keys: &'static str) -> HelpKey {
    HelpKey { what, keys, battery: true }
}

/// The keys sheet, two groups to a column.
pub const HELP: &[(&str, &[HelpKey])] = &[
    (
        "Move",
        &[
            k("Choose a process", "↑ ↓"),
            k("Page by page", "PgUp PgDn"),
            k("First, last", "Home End"),
            k("Step in time", "← →"),
            k("Ten steps", "Shift+← →"),
            k("Longer, shorter range", "{ }"),
            k("Next set of columns", "Tab"),
        ],
    ),
    (
        "Parts",
        &[
            k("Processor", "1"),
            k("Memory", "2"),
            k("Network", "3"),
            k("Graphics", "4"),
            k("Disks", "5"),
            k("History", "6"),
            kb("Battery", "7"),
            k("Another layout", "Ctrl+1..4"),
            k("Every core over time", "G"),
            k("Another interface", "N"),
        ],
    ),
    (
        "Table",
        &[
            k("Tree or list", "T"),
            k("Fold, unfold", "− +"),
            k("Fold everything", "*"),
            k("Threads", "H"),
            k("Kernel threads", "Shift+K"),
            k("Full path", "P"),
            k("One user", "U"),
        ],
    ),
    (
        "Order",
        &[
            k("Choose a column", "F6"),
            k("Column left, right", "< >"),
            k("Processor", "Shift+P"),
            k("Memory", "Shift+M"),
            k("Time", "Shift+T"),
            k("Turn it over", "I"),
        ],
    ),
    (
        "Find",
        &[
            k("Find", "/"),
            k("Next one", "N"),
            k("By pattern", "!"),
            k("Clear", "Esc"),
        ],
    ),
    (
        "Act",
        &[
            k("Send a signal", "F9"),
            k("Less nice, nicer", "F7 F8"),
            k("Tag, move down", "Space"),
            k("Tag with children", "C"),
            k("Untag all", "Shift+U"),
            k("Follow", "Shift+F"),
            k("Pause", "Z"),
        ],
    ),
    (
        "One process",
        &[
            k("Info", "Enter"),
            k("Open files", "L"),
            k("Environment", "E"),
            k("System calls", "S"),
            k("File locks", "X"),
            k("Cores", "A"),
            k("Disk class", "Shift+I"),
        ],
    ),
    (
        "The rest",
        &[
            k("Setup", "F2"),
            kb("Battery", "B"),
            k("These keys", "F1"),
            k("Quit", "Q"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str, c: Option<&str>, shift: bool) -> Press {
        from_gpui(k, c, shift, false, false)
    }

    #[test]
    fn gpui_keys_decode() {
        assert_eq!(key("f10", None, false).key, Key::F(10));
        assert_eq!(key("h", Some("H"), true).key, Key::Char('H'));
        assert_eq!(key("h", None, true).key, Key::Char('H'));
        assert_eq!(key("space", Some(" "), false).key, Key::Char(' '));
        assert_eq!(key("[", Some("{"), true).key, Key::Char('{'));
        assert_eq!(key("\\", Some("\\"), false).key, Key::Char('\\'));
        assert_eq!(key("left", None, true), Press { key: Key::Left, shift: true, ctrl: false, alt: false });
        assert_eq!(key("tab", None, true).key, Key::Tab);
        assert_eq!(key("f", Some("f"), false).key, Key::Char('f'));
        assert_eq!(key("shift", None, true).key, Key::Other);
    }

    #[test]
    fn main_mode_bindings() {
        let m = |k: &str, c: &str, s: bool| action(Mode::Main, key(k, Some(c), s));
        assert_eq!(m("h", "H", true), Some(Action::ToggleThreads));
        assert_eq!(m("h", "h", false), Some(Action::ToggleThreads));
        assert_eq!(m("/", "?", true), Some(Action::Help));
        assert_eq!(m("i", "i", false), Some(Action::Invert));
        assert_eq!(m("i", "I", true), Some(Action::Tab(DetailTab::Io)));
        assert_eq!(m("n", "n", false), Some(Action::Next));
        assert_eq!(m("n", "N", true), Some(Action::IfaceNext));
        assert_eq!(m("b", "b", false), Some(Action::Battery));
        assert_eq!(m("p", "P", true), Some(Action::SortBy(ColId::Cpu)));
        assert_eq!(m("p", "p", false), Some(Action::TogglePath));
        assert_eq!(m("[", "{", true), Some(Action::WiderRange));
        assert_eq!(m("]", "]", false), Some(Action::Nice(-1)));
        assert_eq!(m("space", " ", false), Some(Action::TagMove));
        assert_eq!(m("z", "Z", true), Some(Action::Pause));
        assert_eq!(m("3", "3", false), Some(Action::ToggleBox(Box_::Net)));
        assert_eq!(action(Mode::Main, key("left", None, true)), Some(Action::Cursor(-10)));
        assert_eq!(action(Mode::Main, key("right", None, false)), Some(Action::Cursor(1)));
        assert_eq!(action(Mode::Main, key("f9", None, false)), Some(Action::Kill));
        assert_eq!(action(Mode::Main, key("tab", None, true)), Some(Action::PrevScreen));
        assert_eq!(m("y", "y", false), None);
        assert_eq!(m("g", "g", false), Some(Action::EveryCore));
        assert_eq!(m("b", "B", true), Some(Action::Battery));
        for (k, b) in [("1", Box_::Cpu), ("2", Box_::Mem), ("4", Box_::Gpu), ("5", Box_::Disk), ("6", Box_::Hist), ("7", Box_::Bat)] {
            assert_eq!(m(k, k, false), Some(Action::ToggleBox(b)));
        }
        assert_eq!(m("1", "!", true), Some(Action::FindPattern));
        assert_eq!(m("8", "8", false), None);
        let ctrl = |k: &str| action(Mode::Main, from_gpui(k, None, false, true, false));
        assert_eq!((ctrl("1"), ctrl("4"), ctrl("5")), (Some(Action::Layout(0)), Some(Action::Layout(3)), None));
        assert!(Modal::Iface.is_menu());
        assert_eq!(action(Mode::Modal(Modal::Iface), key("down", None, false)), Some(Action::ModalMove(1)));
        assert_eq!(action(Mode::Modal(Modal::Battery), key("b", Some("B"), true)), Some(Action::Close));
        assert_eq!(action(Mode::Modal(Modal::Battery), key("b", Some("b"), false)), Some(Action::Close));
        assert_eq!(action(Mode::Modal(Modal::Battery), key("down", None, false)), Some(Action::ModalMove(1)));
        assert_eq!(action(Mode::Modal(Modal::Battery), key("escape", None, false)), Some(Action::Close));
    }

    #[test]
    fn prompt_and_modal_bindings() {
        let p = Mode::Find;
        assert_eq!(action(p, key("q", Some("q"), false)), Some(Action::PromptChar('q')));
        assert_eq!(action(p, key("f3", None, false)), Some(Action::MoveSel(1)));
        assert_eq!(action(p, key("n", Some("n"), false)), Some(Action::PromptChar('n')));
        assert_eq!(action(p, key("1", Some("!"), true)), Some(Action::PromptChar('!')));
        assert_eq!(action(p, key("escape", None, false)), Some(Action::PromptCancel));
        let k = Mode::Modal(Modal::Kill);
        assert_eq!(action(k, key("9", Some("9"), false)), Some(Action::SigDigit(9)));
        assert_eq!(action(k, key("right", None, false)), Some(Action::ModalMove(1)));
        assert_eq!(action(k, key("down", None, false)), Some(Action::SigPlain(1)));
        assert_eq!(action(k, key("space", Some(" "), false)), Some(Action::SigDeep));
        assert_eq!(action(k, key("escape", None, false)), Some(Action::Close));
        assert_eq!(action(k, key("enter", None, false)), Some(Action::ModalPick));
        assert_eq!(action(Mode::Modal(Modal::Help), key("q", Some("q"), false)), Some(Action::Close));
        assert_eq!(action(Mode::Modal(Modal::Setup), key("f2", None, false)), Some(Action::Close));
        assert_eq!(action(Mode::Modal(Modal::Setup), key("tab", None, false)), Some(Action::SetupTab(1)));
        assert_eq!(action(Mode::Modal(Modal::Setup), key("tab", None, true)), Some(Action::SetupTab(-1)));
        assert_eq!(action(Mode::Modal(Modal::Setup), key("up", None, true)), Some(Action::SetupShift(-1)));
        assert_eq!(action(Mode::Modal(Modal::Setup), key("space", Some(" "), false)), Some(Action::SetupPress));
        assert_eq!(action(Mode::Modal(Modal::Help), key("/", Some("?"), true)), Some(Action::Close));
    }

    #[test]
    fn every_key_on_the_sheet_does_something() {
        let press = |k: &str| {
            let (shift, k) = match k.strip_prefix("Shift+") {
                Some(k) => (true, k),
                None => (false, k),
            };
            let name = match k {
                "↑" => "up",
                "↓" => "down",
                "←" => "left",
                "→" => "right",
                "PgUp" => "pageup",
                "PgDn" => "pagedown",
                "Esc" => "escape",
                "−" => "-",
                k => k,
            };
            let name = name.to_lowercase();
            key(&name, (name.chars().count() == 1).then(|| if shift { name.to_uppercase() } else { name.clone() }).as_deref(), shift)
        };
        for (group, rows) in HELP {
            for r in rows.iter() {
                if r.keys == "Ctrl+1..4" {
                    for (i, k) in ["1", "2", "3", "4"].iter().enumerate() {
                        assert_eq!(action(Mode::Main, from_gpui(k, None, false, true, false)), Some(Action::Layout(i)));
                    }
                    continue;
                }
                for k in r.keys.split(' ') {
                    assert!(action(Mode::Main, press(k)).is_some(), "{group}, {}: {k} does nothing", r.what);
                }
            }
        }
    }

    #[test]
    fn signal_digits() {
        assert_eq!(sig_after_digit("", 9), ("9".into(), Some(9)));
        assert_eq!(sig_after_digit("1", 5), ("15".into(), Some(15)));
        assert_eq!(sig_after_digit("15", 9), ("59".into(), Some(9)));
        assert_eq!(sig_after_digit("3", 0), ("30".into(), Some(30)));
        assert_eq!(sig_after_digit("9", 0), ("90".into(), None));
    }
}
