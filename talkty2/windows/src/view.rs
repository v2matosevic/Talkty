//! Layout and actions shared by the live window and the native render check.
use crate::{icons::Mark, motion::Motion, paint::*};
use serde_json::Value;
use talkty::{
    pipeline::Host,
    store::{Entry, Retry},
};
use talkty_core::{Check, Model, Planning, Settings};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Book {
    Hints,
    Rules,
    Learned,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Lexicon(Book),
    Home,
    Models(bool),
    Words,
    Settings,
    Audio,
    Cloud,
    Retry,
    Detail(usize),
    Spell,
    Help,
    Destination,
    Behavior,
    Speed,
    General,
    Permissions,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Mic,
    Lang,
    Engine,
    Backup,
    Planning,
    Fidelity,
    Volume,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Toggle {
    PasteLast,
    Hold,
    AutoPaste,
    Clipboard,
    Restore,
    Duck,
    Near,
    Unload,
    Early,
    CloudEarly,
    Vocab,
    Learn,
    Prompt,
    Beam,
    Minimize,
    Login,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Go(Page),
    Hide,
    Minimize,
    Record,
    Test,
    Cancel,
    Copy(usize, bool),
    Pins,
    Pin(usize),
    Find,
    ClearQuery,
    SaveWord,
    AddSuggestion(usize),
    ShowDefaults,
    EditWord(usize),
    ForgetWord(usize),
    ClearWord,
    Remove(usize),
    Clear,
    Toggle(Toggle),
    Choose(Choice),
    Select(Model),
    Apply,
    Import,
    Reset,
    Scroll(i32),
    Play(usize),
    Retry(usize),
    Forget(usize),
    Destination(usize),
    Cursor,
    Resend,
    Download(Option<Model>),
    Paused,
    Privacy,
    CheckVersion,
    OpenRelease,
    Quit,
    Status,
}
pub enum EditType {
    Single,
    Multi,
    Secret,
    Read,
}
pub struct Field {
    pub rect: Box2,
    pub text: String,
    pub kind: EditType,
    pub hint: &'static str,
}
fn field(rect: Box2, text: &str, kind: EditType, hint: &'static str) -> Field {
    Field {
        rect,
        text: text.into(),
        kind,
        hint,
    }
}
fn duration_label(ms: u64) -> String {
    match ms {
        0 => "<1 ms".into(),
        1..1000 => format!("{ms} ms"),
        _ => format!("{:.2} s", ms as f64 / 1000.),
    }
}
pub const HISTORY_ROWS: usize = 7;
pub use talkty_core::vocabulary::SUGGESTIONS;
pub struct View {
    pub s: Settings,
    pub host: Host,
    pub page: Page,
    pub status: String,
    pub motion: Motion,
    pub pins_only: bool,
    pub installed: Vec<Model>,
    pub cuda: bool,
    pub runtime: String,
    pub loading: bool,
    pub ready_ms: Option<u64>,
    pub warn: bool,
    pub active: bool,
    pub working: bool,
    pub recording: bool,
    pub test: bool,
    pub seconds: u64,
    pub levels: [f32; 32],
    pub history: Vec<Entry>,
    pub retries: Vec<Retry>,
    pub query: String,
    pub selected: Option<usize>,
    pub show_defaults: bool,
    pub word_inputs: [String; 3],
    pub editing: Option<(Book, usize)>,
    pub word_draft: Option<[String; 2]>,
    pub offset: usize,
    pub hover: Option<Act>,
    pub focus: Option<usize>,
    pub buttons: Vec<(Box2, Act)>,
    pub devices: Vec<(String, String)>,
    pub targets: Vec<Value>,
    pub draft: Option<Value>,
    pub pending: usize,
    pub login: bool,
    pub downloading: bool,
    pub update: bool,
    pub access: [String; 4],
}
impl View {
    pub fn new(host: Host, mut s: Settings, history: Vec<Entry>, retries: Vec<Retry>) -> Self {
        s.learned = talkty::store::personal_spellings(&s, &history);
        Self {
            s,
            host,
            page: Page::Home,
            status: String::new(),
            motion: Motion::default(),
            pins_only: false,
            installed: vec![],
            cuda: false,
            runtime: String::new(),
            loading: false,
            ready_ms: None,
            warn: false,
            active: false,
            working: false,
            recording: false,
            test: false,
            seconds: 0,
            levels: [0.; 32],
            history,
            retries,
            query: String::new(),
            selected: None,
            show_defaults: false,
            word_inputs: Default::default(),
            editing: None,
            word_draft: None,
            offset: 0,
            hover: None,
            focus: None,
            buttons: vec![],
            devices: vec![],
            targets: vec![],
            draft: None,
            pending: 0,
            login: false,
            downloading: false,
            update: false,
            access: std::array::from_fn(|_| "Checking…".into()),
        }
    }
    pub fn hit(&self, p: (i32, i32)) -> Option<Act> {
        self.buttons
            .iter()
            .rev()
            .find_map(|&(b, a)| inside(b, p).then_some(a))
    }
    // Painting the shell must not rebuild a user's dictionary or copy the text
    // of an open transcript at microphone frame rate.
    fn edit_boxes(&self) -> &'static [Box2] {
        match self.page {
            Page::Lexicon(Book::Hints) => &[[37, 180, 411, 22]],
            Page::Lexicon(Book::Rules) => &[[37, 180, 179, 22], [277, 180, 171, 22]],
            Page::Words => &[[37, 183, 456, 104], [37, 352, 456, 165]],
            Page::Audio => &[[38, 177, 295, 22]],
            Page::Cloud => &[[38, 177, 459, 22], [38, 322, 459, 22]],
            Page::Spell => &[[38, 208, 459, 23], [38, 299, 459, 23]],
            Page::Detail(_) => &[[37, 173, 456, 202], [37, 437, 456, 83]],
            _ => &[],
        }
    }
    pub fn fields(&self) -> Vec<Field> {
        use EditType::*;
        let s = &self.s;
        let bounds = self.edit_boxes();
        match self.page {
            Page::Home => vec![field(
                [59, 191, if self.retries.is_empty() { 302 } else { 231 }, 22],
                &self.query,
                Single,
                "Search history",
            )],
            Page::Lexicon(Book::Hints) => vec![field(
                bounds[0],
                &self.word_inputs[0],
                Single,
                "Find or add a spelling",
            )],
            Page::Lexicon(Book::Rules) => vec![
                field(bounds[0], &self.word_inputs[1], Single, "Heard"),
                field(bounds[1], &self.word_inputs[2], Single, "Replace with"),
            ],
            Page::Words => vec![
                field(
                    bounds[0],
                    &s.dictionary.terms.join("\r\n"),
                    Multi,
                    "One word or name per line",
                ),
                field(
                    bounds[1],
                    &s.dictionary
                        .replace
                        .iter()
                        .map(|(k, v)| {
                            format!(
                                "{}{} = {}",
                                if s.dictionary.exact.contains(k) {
                                    "!"
                                } else {
                                    ""
                                },
                                k,
                                v
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\r\n"),
                    Multi,
                    "Example   post gres = PostgreSQL",
                ),
            ],
            Page::Audio => vec![field(bounds[0], &s.shortcut, Single, "Alt+Q")],
            Page::Cloud => vec![
                field(
                    bounds[0],
                    "",
                    Secret,
                    if s.cloud_key.is_empty() {
                        "OpenRouter API key"
                    } else {
                        "Saved securely. Leave blank to keep."
                    },
                ),
                field(bounds[1], &s.prompt_model, Single, "Prompt model"),
            ],
            Page::Spell => vec![
                field(bounds[0], "", Single, "Words Talkty heard"),
                field(bounds[1], "", Single, "Exact spelling"),
            ],
            Page::Detail(i) => self
                .history
                .get(i)
                .map(|e| {
                    vec![
                        field(bounds[0], &e.text, Read, ""),
                        field(bounds[1], e.original(), Read, ""),
                    ]
                })
                .unwrap_or_default(),
            _ => vec![],
        }
    }
    fn add(&mut self, c: &Canvas, b: Box2, a: Act) -> bool {
        let hot = self.hover == Some(a) || self.focus == Some(self.buttons.len());
        if self.focus == Some(self.buttons.len()) {
            let [x, y, w, h] = b;
            c.rect([x - 2, y - 2, w + 4, h + 4], 10, RED)
        }
        self.buttons.push((b, a));
        hot
    }
    fn button(&mut self, c: &mut Canvas, b: Box2, t: &str, a: Act, primary: bool) {
        let hot = self.add(c, b, a);
        let bg = match (primary, hot) {
            (true, true) => 0xffffff,
            (true, false) => 0xe3e5ec,
            (false, true) => 0x353942,
            _ => INPUT,
        };
        c.rect(b, 9, bg);
        c.middle(t, b, 14, 600, if primary { BG } else { WHITE })
    }
    fn switch(&mut self, c: &mut Canvas, b: Box2, on: bool, a: Toggle) {
        let [x, y, w, h] = b;
        let hot = self.add(c, b, Act::Toggle(a));
        c.rect(
            b,
            12,
            if on {
                WHITE
            } else if hot {
                0x545863
            } else {
                0x3e414d
            },
        );
        c.rect(
            [x + if on { w - h + 3 } else { 3 }, y + 3, h - 6, h - 6],
            9,
            if on { BG } else { LIGHT },
        )
    }
    fn row(&mut self, c: &mut Canvas, y: i32, title: &str, detail: &str, a: Act) {
        use Act::{Choose, Go};
        let mark = match a {
            Go(Page::Audio) | Act::Privacy => Mark::Mic,
            Go(Page::Behavior) => Mark::Pointer,
            Go(Page::General) => Mark::Tune,
            Go(Page::Speed) => Mark::Device,
            Go(Page::Cloud) | Choose(Choice::Backup) => Mark::Cloud,
            Go(Page::Destination) | Act::Destination(_) => Mark::Link,
            Go(Page::Help) => Mark::Info,
            Go(Page::Permissions) => Mark::Lock,
            Choose(Choice::Engine) | Go(Page::Models(_)) => Mark::Device,
            Choose(Choice::Volume) => Mark::Speaker,
            Choose(Choice::Mic) => Mark::Mic,
            Act::Import => Mark::Undo,
            Choose(Choice::Planning) => Mark::Stack,
            Choose(Choice::Fidelity) => Mark::Check,
            Act::Cursor => Mark::Pointer,
            _ => Mark::Tune,
        };
        let b = [22, y, 496, 50];
        let hot = self.add(c, b, a);
        if hot {
            c.rect(b, 12, HOVER)
        }
        c.mark(mark, 44, y + 25, 20, if hot { WHITE } else { DIM });
        c.text(title, [68, y, 185, 50], 15, 500, WHITE);
        c.text(
            detail,
            [255, y, 223, 50],
            14,
            400,
            if hot { WHITE } else { DIM },
        );
        c.mark(Mark::Right, 497, y + 25, 15, DIM);
        c.rect([68, y + 50, 438, 1], 0, EDGE);
    }
    fn toggle(&mut self, c: &mut Canvas, y: i32, title: &str, detail: &str, on: bool, a: Toggle) {
        let mark = match a {
            Toggle::Hold | Toggle::PasteLast => Mark::Keyboard,
            Toggle::AutoPaste | Toggle::Near => Mark::Pointer,
            Toggle::Clipboard => Mark::Copy,
            Toggle::Restore => Mark::Undo,
            Toggle::Duck => Mark::Speaker,
            Toggle::Early | Toggle::CloudEarly => Mark::Clock,
            Toggle::Beam => Mark::Search,
            Toggle::Unload | Toggle::Login => Mark::Device,
            Toggle::Minimize => Mark::Minus,
            Toggle::Prompt | Toggle::Vocab | Toggle::Learn => Mark::Book,
        };
        c.mark(mark, 39, y + 22, 19, if on { LIGHT } else { DIM });
        c.text(title, [65, y, 387, 23], 15, 500, WHITE);
        c.text(detail, [65, y + 21, 390, 21], 13, 400, DIM);
        self.switch(c, [470, y + 10, 43, 23], on, a);
    }
    fn mark_button(&mut self, c: &Canvas, b: Box2, mark: Mark, a: Act, active: bool) {
        let hot = self.add(c, b, a);
        if hot || active {
            c.rect(
                b,
                9,
                if active && matches!(a, Act::Cancel) {
                    DARK_RED
                } else {
                    HOVER
                },
            )
        }
        c.mark(
            mark,
            b[0] + b[2] / 2,
            b[1] + b[3] / 2,
            18,
            if active {
                if matches!(a, Act::Cancel) { RED } else { AMBER }
            } else if hot {
                WHITE
            } else {
                DIM
            },
        );
    }
    pub fn filtered(&self) -> Vec<usize> {
        self.history
            .iter()
            .enumerate()
            .filter(|(_, e)| (!self.pins_only || e.pinned) && e.matches(&self.query))
            .map(|(i, _)| i)
            .collect()
    }
    fn hint(&self) -> Option<&'static str> {
        let action = self
            .focus
            .and_then(|i| self.buttons.get(i).map(|p| p.1))
            .or(self.hover)?;
        Some(match action {
            Act::Go(Page::Spell) => "Use selected words for a spelling correction",
            Act::AddSuggestion(_) => "Add to hints",
            Act::ShowDefaults => "Show or hide built-in hints",
            Act::SaveWord => "Save   Enter",
            Act::EditWord(_) => "Edit",
            Act::ForgetWord(_) => {
                if self.page == Page::Lexicon(Book::Learned) {
                    "Forget spelling"
                } else {
                    "Remove"
                }
            }
            Act::Pin(i) => {
                if self.history.get(i).is_some_and(|e| e.pinned) {
                    "Unpin transcript"
                } else {
                    "Keep this transcript"
                }
            }
            Act::Pins => {
                if self.pins_only {
                    "Show all transcripts"
                } else {
                    "Show pinned transcripts"
                }
            }
            Act::Copy(..) => "Copy transcript",
            Act::Clear => "Clear unpinned history",
            Act::ClearQuery => "Clear search",
            Act::Find => "Search history   Ctrl+F",
            Act::Go(Page::Help) => "Setup, import & updates",
            Act::Go(Page::Retry) => "Play or retry recordings",
            Act::Go(Page::Detail(_)) => "Open transcript",
            Act::Go(Page::Models(_)) => "Browse models",
            Act::Go(Page::Destination) => {
                if self.draft.is_some() {
                    "Draft destination"
                } else if self.s.paste {
                    "Paste at cursor"
                } else if self.s.clipboard {
                    "Clipboard"
                } else {
                    "History only"
                }
            }
            Act::Record => "Start recording",
            Act::Cancel if self.recording => "Stop and transcribe",
            Act::Cancel => "Cancel this take",
            Act::Hide => "Hide in tray",
            Act::Minimize => "Minimize",
            Act::Quit => "Quit Talkty",
            Act::Select(_) if self.active => "Finish this take to switch models",
            _ => return None,
        })
    }
    fn pager(&mut self, c: &mut Canvas, y: i32, total: usize, step: usize) {
        if total > step {
            let range = format!(
                "{}–{} of {}",
                self.offset + 1,
                total.min(self.offset + step),
                total
            );
            c.middle(&range, [201, y, 138, 33], 13, 400, DIM);
            if self.offset > 0 {
                self.mark_button(
                    c,
                    [162, y, 32, 32],
                    Mark::Left,
                    Act::Scroll(-(step as i32)),
                    false,
                )
            }
            if self.offset + step < total {
                self.mark_button(
                    c,
                    [346, y, 32, 32],
                    Mark::Right,
                    Act::Scroll(step as i32),
                    false,
                )
            }
        }
    }
    pub fn destination(v: &Value) -> String {
        format!(
            "{} / {}",
            v["workspaceName"].as_str().unwrap_or("?"),
            v["targetName"].as_str().unwrap_or("?")
        )
    }
    pub fn ticker(&self) -> String {
        format!("{:02}:{:02}", self.seconds / 60, self.seconds % 60)
    }
    pub fn warning(&self) -> Option<(Mark, &'static str)> {
        self.warn.then(|| {
            if self.status.contains("Check paste") {
                (Mark::Info, "Check paste")
            } else if self.status.contains("Ctrl+V") || self.status.contains("Paste manually") {
                (Mark::Copy, "Ctrl + V")
            } else if self.status.contains("key") {
                (Mark::Lock, "Add key")
            } else if self.status.contains("No speech") || self.status.contains("No audio") {
                (Mark::Mic, "No voice")
            } else if self.status.contains("History") {
                (Mark::Clock, "History")
            } else if !self.retries.is_empty() {
                (Mark::Replay, "Retry")
            } else {
                (Mark::Info, "Talkty")
            }
        })
    }
    pub fn overlay(&self, c: &mut Canvas) {
        Capsule {
            recording: self.recording,
            working: self.working,
            seconds: self.seconds,
            levels: &self.levels,
            motion: &self.motion,
            warning: self.warning(),
        }
        .overlay(c)
    }
    pub fn needs_key(&self) -> bool {
        self.s.model.cloud() && self.s.cloud_key.is_empty()
    }
    pub fn runtime_badge(&self) -> (&str, u32) {
        if self.needs_key() {
            ("Add key", AMBER)
        } else if self.loading {
            (
                if self.s.model.cloud() {
                    "Connecting"
                } else {
                    "Loading"
                },
                LILAC,
            )
        } else if self.runtime == "Set up" {
            ("Set up", LILAC)
        } else if self.runtime == "Idle" {
            ("Idle", DIM)
        } else if self.runtime.is_empty() {
            ("Offline", AMBER)
        } else {
            (&self.runtime, GREEN)
        }
    }
    fn badge(&self, c: &mut Canvas, hot: bool) {
        let (badge, col) = self.runtime_badge();
        let x = if self.loading { 264 } else { 285 };
        c.rect([x, 13, 372 - x, 28], 14, if hot { HOVER } else { CARD });
        if self.loading {
            let phase = self.motion.phase * 5.8;
            c.arc(((x + 17) as f32, 27.), 6., (phase, phase + 4.4), 1.8, LILAC);
        } else {
            c.rect([x + 12, 24, 7, 7], 4, col);
        }
        c.text(
            badge,
            [x + 28, 13, 341 - x, 28],
            12,
            600,
            if self.needs_key() { AMBER } else { LIGHT },
        );
    }
    fn radio(&self, c: &Canvas, y: i32, current: bool) {
        c.rect(
            [41, y + 22, 20, 20],
            10,
            if current { WHITE } else { 0x5c606d },
        );
        c.rect([43, y + 24, 16, 16], 8, CARD);
        if current {
            if self.loading && (self.recording || self.working) {
                c.rect([40, y + 21, 22, 22], 11, CARD);
                let phase = self.motion.phase * 5.8;
                c.arc((51., (y + 32) as f32), 9., (phase, phase + 4.4), 2., LILAC);
            } else {
                c.rect([47, y + 28, 8, 8], 4, WHITE);
            }
        }
    }
    /// Invalidate only the animated pixels. History filters, edit controls
    /// and the list of models stay untouched on a loading tick.
    pub fn update_spinner(&self, hwnd: windows_sys::Win32::Foundation::HWND) {
        if self.page == Page::Home || !(self.recording || self.working) {
            let hot = self.hover
                == Some(Act::Go(if self.s.model.cloud() {
                    Page::Cloud
                } else {
                    Page::Speed
                }));
            crate::native::refresh_region(hwnd, [264, 13, 108, 28], |c| self.badge(c, hot));
        }
        if (self.recording || self.working)
            && matches!(self.page, Page::Models(_))
            && let Some(([_, y, _, _], _)) = self
                .buttons
                .iter()
                .find(|(_, a)| *a == Act::Select(self.s.model))
        {
            crate::native::refresh_region(hwnd, [40, y + 21, 22, 22], |c| self.radio(c, *y, true));
        }
    }
    pub fn tab(&self) -> usize {
        match self.page {
            Page::Models(_) => 1,
            Page::Words | Page::Spell | Page::Lexicon(_) => 2,
            Page::Settings
            | Page::Behavior
            | Page::General
            | Page::Speed
            | Page::Audio
            | Page::Cloud
            | Page::Help
            | Page::Permissions => 3,
            _ => 0,
        }
    }
    pub fn render(&mut self, c: &mut Canvas) {
        use Act::*;
        use Page::*;
        self.buttons.clear();
        c.rect([0, 0, W, H], 0, BG);
        c.brand(25, 16);
        c.text("Talkty", [54, 6, 104, 43], 18, 600, WHITE);
        if (self.recording || self.working) && self.page != Home {
            self.signal(c, (267, 27), 17, 4, 19.);
            c.text(&self.ticker(), [319, 5, 60, 44], 13, 500, LIGHT);
            self.mark_button(
                c,
                [381, 10, 36, 34],
                if self.recording {
                    Mark::Stop
                } else {
                    Mark::Close
                },
                Cancel,
                true,
            )
        } else {
            let destination = if self.s.model.cloud() { Cloud } else { Speed };
            let x = if self.loading { 264 } else { 285 };
            let hot = self.add(c, [x, 10, 372 - x, 34], Go(destination));
            self.badge(c, hot);
            self.mark_button(c, [381, 10, 36, 34], Mark::Info, Go(Help), false)
        }
        self.mark_button(c, [429, 10, 36, 34], Mark::Minus, Minimize, false);
        self.mark_button(c, [477, 10, 36, 34], Mark::Close, Hide, false);
        let tab = self.tab();
        c.rect([23, 54, 494, 41], 12, INPUT);
        let x = 26 + (self.motion.x() * 122.).round() as i32;
        c.rect([x, 58, 122, 35], 10, 0x15161a);
        c.rect([x, 57, 122, 35], 9, 0x393b43);
        for (i, (label, page, mark)) in [
            ("History", Home, Mark::Clock),
            ("Models", Models(self.s.model.cloud()), Mark::Stack),
            ("Words", Lexicon(Book::Hints), Mark::Book),
            ("Settings", Settings, Mark::Tune),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 26 + i as i32 * 122;
            if i == 2 && self.word_draft.is_some() && self.page != Page::Words {
                c.rect([x + 90, 71, 6, 6], 3, AMBER);
            }
            let hot = self.add(c, [x, 57, 122, 35], Go(page));
            if hot && i != tab && !self.motion.sliding() {
                c.rect([x, 57, 122, 35], 9, HOVER)
            }
            c.mark(
                mark,
                x + 25,
                74,
                17,
                if i == tab {
                    WHITE
                } else if hot {
                    LIGHT
                } else {
                    DIM
                },
            );
            c.text(
                label,
                [x + 41, 56, 78, 36],
                14,
                if i == tab { 600 } else { 400 },
                if i == tab || hot { WHITE } else { DIM },
            )
        }
        match self.page {
            Home => self.home(c),
            Lexicon(tab) => self.word_book(c, tab),
            Models(cloud) => self.models(c, cloud),
            Page::Retry => self.retry_page(c),
            Detail(i) => {
                if let Some(e) = self.history.get(i) {
                    c.text(
                        &format!("{}   ·   {}", stamp(&e.timestamp), e.source),
                        [24, 117, 470, 30],
                        15,
                        600,
                        LIGHT,
                    );
                    c.text("Original", [24, 392, 92, 24], 14, 600, LIGHT);
                    if let Some(reason) = e.delivery {
                        c.text(reason.message(), [121, 392, 392, 24], 13, 400, AMBER);
                    } else if let Some(ms) = e.processing_ms {
                        let total = duration_label(ms);
                        let label = match &e.timing {
                            Some(t) if t.reused_pause => format!("Early result   ·   {total}"),
                            Some(t) if t.requests > 1 => format!("Retried   ·   {total}"),
                            Some(t) if t.response_ms.is_some() => format!(
                                "Cloud {}   ·   Total {total}",
                                duration_label(t.response_ms.unwrap_or_default())
                            ),
                            _ => format!("Total {total}"),
                        };
                        c.middle(&label, [226, 392, 290, 24], 12, 400, DIM);
                    }
                    self.button(c, [24, 546, 118, 39], "Copy", Copy(i, false), true);
                    self.button(
                        c,
                        [151, 546, 133, 39],
                        "Copy original",
                        Copy(i, true),
                        false,
                    );
                    self.button(c, [293, 546, 130, 39], "Spelling", Go(Spell), false);
                    c.mark(Mark::Plus, 311, 565, 14, DIM);
                    self.button(c, [432, 546, 84, 39], "Delete", Remove(i), false);
                }
            }
            _ => self.settings(c),
        }
        if self.page != Home {
            for &[x, y, w, h] in self.edit_boxes() {
                c.rect([x - 12, y - 10, w + 24, h + 20], 10, INPUT)
            }
        }
        let total = if self.page == Home {
            self.filtered().len()
        } else {
            0
        };
        let paged = total > HISTORY_ROWS;
        let width = if paged { 311 } else { 492 };
        let status = if self.warn || self.loading {
            self.status.clone()
        } else if self.page == Home
            && let Some(target) = self.draft.as_ref()
        {
            Self::destination(target)
        } else if let Some(hint) = self.hint() {
            hint.to_owned()
        } else if self.active && self.page != Home {
            if self.test {
                "Microphone test".into()
            } else {
                String::new()
            }
        } else if self.page == Home && self.selected.is_some() {
            "Enter  Copy     Ctrl + Enter  Open".into()
        } else if self.page == Home && (self.status.is_empty() || self.recording || self.working) {
            if self.active {
                String::new()
            } else if self.s.paste_last {
                "Alt + Shift + Q    Paste last".into()
            } else {
                String::new()
            }
        } else {
            self.status.clone()
        };
        if !status.is_empty() {
            self.add(c, [24, 607, width, 34], Status);
            let col = if self.warn {
                AMBER
            } else if self.working || self.loading {
                LILAC
            } else {
                LIGHT
            };
            if self.warn {
                c.mark(Mark::Info, 34, 624, 16, col);
            }
            c.text(
                &status,
                [if self.warn { 50 } else { 26 }, 606, width - 26, 38],
                13,
                400,
                col,
            );
        }
        if paged {
            c.middle(
                &format!(
                    "{}–{} / {}",
                    self.offset + 1,
                    total.min(self.offset + HISTORY_ROWS),
                    total
                ),
                [366, 605, 104, 38],
                12,
                500,
                DIM,
            );
            if self.offset > 0 {
                self.mark_button(
                    c,
                    [334, 607, 34, 34],
                    Mark::Left,
                    Scroll(-(HISTORY_ROWS as i32)),
                    false,
                );
            }
            if self.offset + HISTORY_ROWS < total {
                self.mark_button(
                    c,
                    [474, 607, 36, 34],
                    Mark::Right,
                    Scroll(HISTORY_ROWS as i32),
                    false,
                );
            }
        }
    }
    pub fn move_result(&mut self, by: i32) {
        let n = self.filtered().len();
        if n == 0 {
            self.selected = None;
            return;
        }
        let row = self
            .selected
            .map_or(self.offset, |i| i.saturating_add_signed(by as isize))
            .min(n - 1);
        self.selected = Some(row);
        self.offset = self
            .offset
            .min(row)
            .max((row + 1).saturating_sub(HISTORY_ROWS));
    }
    pub fn scroll_history(&mut self, rows: i32) {
        let end = self.filtered().len().saturating_sub(HISTORY_ROWS);
        self.offset = self.offset.saturating_add_signed(rows as isize).min(end);
        self.selected = None;
    }
    fn recorder(&self, c: &mut Canvas, hot: bool) {
        let ink = if self.working { LILAC } else { RED };
        let cx = 49;
        let cy = 139;
        let r = if self.recording {
            24 + (self.levels[31] * 4.) as i32
        } else if hot {
            26
        } else {
            24
        };
        c.rect(
            [cx - r, cy - r, r * 2, r * 2],
            r,
            blend(BG, ink, if hot { 0.24 } else { 0.12 }),
        );
        c.rect(
            [cx - 20, cy - 20, 40, 40],
            20,
            if hot { blend(ink, WHITE, 0.12) } else { ink },
        );
        if self.working {
            let p = self.motion.phase * 5.;
            c.arc((cx as f32, cy as f32), 9.5, (p, p + 4.5), 2.25, 0x21172e);
        } else {
            c.mark(
                if self.recording {
                    Mark::Stop
                } else {
                    Mark::Mic
                },
                cx,
                cy,
                22,
                0x301519,
            )
        }
        let shortcut = if self.active {
            self.ticker()
        } else {
            self.s.shortcut.replace('+', " + ")
        };
        let width = (shortcut.chars().count() as i32 * 7 + 17).clamp(59, 145);
        c.rect([87, 127, width, 24], 7, INPUT);
        c.middle(&shortcut, [87, 127, width, 24], 12, 600, LIGHT);
        let start = 87 + width + 17;
        let end = 273;
        let count = ((end - start) / 5).max(3) as usize;
        if self.recording || self.working {
            self.signal(c, ((start + end) / 2, cy), count, 5, 30.)
        } else {
            for i in 0..count {
                let x = (start + end) / 2 + i as i32 * 5 - (count as i32 - 1) * 5 / 2;
                c.rect([x - 1, 138, 2, 2], 1, 0x474950)
            }
        }
    }
    pub fn live_region(&self) -> Box2 {
        if self.page == Page::Home {
            [20, 107, 260, 65]
        } else {
            [221, 5, 158, 44]
        }
    }
    pub fn live_frame(&self, c: &mut Canvas) {
        c.rect(self.live_region(), 0, BG);
        if self.page == Page::Home {
            self.recorder(c, self.hover == Some(Act::Cancel))
        } else {
            self.signal(c, (267, 27), 17, 4, 19.);
            c.text(&self.ticker(), [319, 5, 60, 44], 13, 500, LIGHT);
        }
    }
    fn home(&mut self, c: &mut Canvas) {
        use Act::*;
        let hot = self.add(
            c,
            [20, 107, 260, 65],
            if self.active { Cancel } else { Record },
        );
        self.recorder(c, hot);
        let cloud = self.s.model.cloud();
        let model_area = [291, 120, 178, 38];
        if self.add(c, model_area, Go(Page::Models(cloud))) {
            c.rect(model_area, 10, HOVER)
        }
        c.mark(
            if cloud { Mark::Cloud } else { Mark::Device },
            305,
            139,
            17,
            DIM,
        );
        c.text(
            self.s.model.info().name,
            [322, 120, 122, 38],
            14,
            500,
            if self.needs_key() { AMBER } else { LIGHT },
        );
        c.mark(Mark::Down, 456, 139, 13, DIM);
        let mark = if self.draft.is_some() {
            Mark::Link
        } else if self.s.paste {
            Mark::Pointer
        } else if self.s.clipboard {
            Mark::Copy
        } else {
            Mark::Clock
        };
        self.mark_button(
            c,
            [478, 120, 38, 38],
            mark,
            Go(Page::Destination),
            self.draft.is_some(),
        );
        let edge = if self.retries.is_empty() { 516 } else { 445 };
        let search = [24, 182, edge - 24, 40];
        self.add(c, search, Find);
        c.rect(search, 12, INPUT);
        c.mark(Mark::Search, 43, 202, 17, DIM);
        if self.query.is_empty() {
            c.middle("Ctrl + F", [edge - 143, 182, 64, 40], 12, 500, DIM);
        } else {
            self.mark_button(c, [edge - 123, 185, 37, 34], Mark::Close, ClearQuery, false);
        }
        c.rect([edge - 75, 191, 1, 22], 0, 0x373a42);
        let pins = self.history.iter().filter(|e| e.pinned).count();
        let hot = self.add(c, [edge - 69, 185, 65, 34], Pins);
        if hot || self.pins_only {
            c.rect([edge - 69, 185, 65, 34], 8, HOVER)
        }
        let color = if self.pins_only {
            AMBER
        } else if hot {
            WHITE
        } else {
            LIGHT
        };
        c.mark(Mark::Star, edge - 51, 202, 17, color);
        c.middle(&pins.to_string(), [edge - 39, 182, 32, 40], 13, 500, color);
        if !self.retries.is_empty() {
            let retry = [453, 182, 63, 40];
            let hot = self.add(c, retry, Go(Page::Retry));
            c.rect(retry, 11, if hot { HOVER } else { INPUT });
            c.mark(Mark::Replay, 470, 202, 18, AMBER);
            c.middle(
                &self.retries.len().to_string(),
                [482, 182, 30, 40],
                13,
                600,
                AMBER,
            );
        }
        let hits = self.filtered();
        self.offset = self.offset.min(hits.len().saturating_sub(HISTORY_ROWS));
        if hits.is_empty() {
            c.mark(
                if self.pins_only {
                    Mark::Star
                } else {
                    Mark::Clock
                },
                270,
                392,
                29,
                DIM,
            );
            c.middle(
                if self.pins_only && pins == 0 {
                    "No pins yet"
                } else if !self.query.is_empty() {
                    "No matches"
                } else {
                    "Your history starts here"
                },
                [24, 415, 492, 34],
                18,
                600,
                LIGHT,
            );
            c.middle(
                if self.pins_only && pins == 0 {
                    "Star a transcript to keep it."
                } else if !self.query.is_empty() {
                    "Try another word."
                } else {
                    "Press the shortcut to start and stop."
                },
                [24, 450, 492, 30],
                14,
                400,
                DIM,
            );
            if self.s.onboarding && !self.pins_only && self.query.is_empty() {
                self.button(c, [180, 503, 180, 37], "Import Talkty 1", Import, false)
            }
        }
        let progress = self.motion.arrival();
        let slide = if self.offset == 0 && hits.first() == Some(&0) {
            (1. - progress).powi(3)
        } else {
            0.
        };
        let today = chrono::Local::now().date_naive();
        for (n, &i) in hits.iter().skip(self.offset).take(HISTORY_ROWS).enumerate() {
            let y = 232 + 52 * n as i32 - (10. * slide) as i32;
            let b = [21, y, 494, 51];
            let row = self.add(c, b, Go(Page::Detail(i)));
            let highlighted = self.selected == Some(n + self.offset);
            let hot = row || self.hover == Some(Pin(i)) || self.hover == Some(Copy(i, false));
            if hot || highlighted {
                c.rect(b, 10, if highlighted { HOVER } else { CARD });
            } else if n == 0 && slide > 0. {
                c.rect(b, 10, blend(BG, GREEN, slide * 0.19));
            }
            let e = &self.history[i];
            let pinned = e.pinned;
            let snippet = e
                .text
                .chars()
                .take(140)
                .collect::<String>()
                .replace(['\r', '\n'], " ");
            c.text(&snippet, [30, y + 1, 388, 26], 15, 500, WHITE);
            let mut meta = match chrono::DateTime::parse_from_rfc3339(&e.timestamp) {
                Ok(t) => {
                    let local = t.with_timezone(&chrono::Local);
                    match (today - local.date_naive()).num_days() {
                        0 => local.format("%H:%M").to_string(),
                        1 => local.format("Yesterday   %H:%M").to_string(),
                        _ => local.format("%d %b   %H:%M").to_string(),
                    }
                }
                Err(_) => stamp(&e.timestamp),
            };
            if !e.source.is_empty() && e.source != self.s.model.info().name {
                meta.push_str(&format!("   ·   {}", e.source));
            }
            if e.delivery.is_some() {
                meta.push_str("   ·   Check paste");
            }
            if e.raw_transcription.is_some() {
                meta.push_str("   ·   Prompt");
            }
            if (hot || highlighted)
                && e.delivery.is_none()
                && let Some(ms) = e.processing_ms
            {
                meta.push_str(&format!("   ·   {}", duration_label(ms)))
            }
            c.text(
                &meta,
                [30, y + 25, 386, 21],
                12,
                400,
                if e.delivery.is_some() { AMBER } else { DIM },
            );
            if n + 1 < HISTORY_ROWS.min(hits.len().saturating_sub(self.offset)) {
                c.rect([30, y + 51, 477, 1], 0, EDGE);
            }
            let star = self.add(c, [422, y + 6, 40, 39], Pin(i));
            if pinned || star || hot || highlighted || n == 0 {
                c.mark(
                    Mark::Star,
                    442,
                    y + 26,
                    17,
                    if pinned {
                        AMBER
                    } else if star {
                        WHITE
                    } else {
                        DIM
                    },
                );
            }
            let copy = self.add(c, [469, y + 6, 40, 39], Copy(i, false));
            let done = self.motion.copied(i);
            c.mark(
                if done { Mark::Check } else { Mark::Copy },
                489,
                y + 26,
                18,
                if done {
                    GREEN
                } else if copy {
                    WHITE
                } else {
                    DIM
                },
            );
        }
    }
    fn models(&mut self, c: &mut Canvas, cloud: bool) {
        use Act::*;
        for (i, t) in ["On this PC", "Cloud"].iter().enumerate() {
            let b = [24 + i as i32 * 125, 118, 119, 38];
            let active = cloud == (i == 1);
            let hot = self.add(c, b, Go(Page::Models(i == 1)));
            c.rect(
                b,
                10,
                if active {
                    WHITE
                } else if hot {
                    HOVER
                } else {
                    CARD
                },
            );
            c.middle(t, b, 14, 600, if active { BG } else { LIGHT });
        }
        self.button(
            c,
            [342, 118, 174, 38],
            &self.s.language.to_uppercase(),
            Choose(Choice::Lang),
            false,
        );
        c.mark(Mark::Globe, 373, 137, 17, LIGHT);
        c.mark(Mark::Down, 489, 137, 13, DIM);
        c.text(
            if self.active {
                "Available after this take"
            } else if !cloud && self.runtime == "Set up" {
                "Download a model to start"
            } else if cloud {
                "OpenRouter    ·    Paid per request"
            } else {
                "Offline    ·    Audio stays on this PC"
            },
            [24, 163, 492, 27],
            14,
            400,
            DIM,
        );
        let mut models = Model::ALL
            .iter()
            .copied()
            .filter(|m| m.cloud() == cloud)
            .collect::<Vec<_>>();
        models.sort_by_key(|m| match m {
            Model::TurboLite | Model::Mai => 0,
            Model::Turbo | Model::Mai25 => 1,
            Model::Large | Model::Scribe => 2,
            _ => 3,
        });
        for (i, &model) in models.iter().skip(self.offset).take(5).enumerate() {
            let exists = cloud || self.installed.contains(&model);
            let current = model == self.s.model;
            let y = 203 + 71 * i as i32;
            let b = [24, y, 492, 64];
            let action = if exists {
                Select(model)
            } else {
                Download(Some(model))
            };
            let hot = self.add(c, b, action);
            c.rect(
                b,
                12,
                if hot {
                    HOVER
                } else if current {
                    CARD
                } else {
                    BG
                },
            );
            self.radio(c, y, current);
            c.text(model.info().name, [77, y + 6, 310, 26], 16, 600, WHITE);
            c.text(model.info().detail, [77, y + 31, 320, 26], 13, 400, DIM);
            if !exists && !self.active {
                c.rect([406, y + 14, 99, 36], 9, if hot { 0x343741 } else { HOVER });
            }
            let caption = if self.active && !current {
                String::new()
            } else if !exists {
                "Download".into()
            } else if current {
                if self.loading && (self.recording || self.working) {
                    if cloud {
                        "Connecting".into()
                    } else {
                        "Loading".into()
                    }
                } else if let Some(ms) = self.ready_ms {
                    format!("Switch  ·  {}", duration_label(ms))
                } else {
                    String::new()
                }
            } else if hot {
                "Select".into()
            } else if !cloud {
                c.mark(Mark::Check, 455, y + 32, 15, DIM);
                String::new()
            } else {
                String::new()
            };
            c.middle(
                &caption,
                if current && exists {
                    [375, y + 14, 134, 36]
                } else {
                    [402, y + 14, 105, 36]
                },
                if current && exists { 12 } else { 13 },
                if current && exists { 500 } else { 600 },
                if current && self.loading {
                    LILAC
                } else if hot || !exists {
                    WHITE
                } else {
                    DIM
                },
            );
        }
        self.pager(c, 563, models.len(), 5);
        if self.downloading {
            self.button(c, [403, 562, 113, 34], "Pause", Paused, false)
        }
    }
    fn retry_page(&mut self, c: &mut Canvas) {
        c.text("To retry", [24, 112, 330, 38], 20, 600, WHITE);
        c.text("Saved to History only", [24, 149, 492, 27], 13, 400, DIM);
        if self.retries.is_empty() {
            c.middle(
                "No recordings waiting for retry",
                [24, 304, 492, 50],
                16,
                500,
                LIGHT,
            )
        }
        for n in 0..self.retries.len().saturating_sub(self.offset).min(5) {
            let i = self.offset + n;
            let y = 193 + n as i32 * 72;
            c.rect([24, y, 492, 62], 10, CARD);
            c.text(&self.retries[i].label, [37, y, 236, 62], 13, 500, LIGHT);
            self.button(c, [280, y + 13, 64, 36], "Play", Act::Play(i), false);
            self.button(c, [351, y + 13, 65, 36], "Retry", Act::Retry(i), true);
            self.button(c, [423, y + 13, 84, 36], "Discard", Act::Forget(i), false);
        }
        self.pager(c, 564, self.retries.len(), 5)
    }
}
fn stamp(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|t| t.format("%d %b   %H:%M").to_string())
        .unwrap_or_else(|_| value.chars().take(16).collect::<String>().replace('T', " "))
}

impl View {
    fn word_book(&mut self, c: &mut Canvas, tab: Book) {
        use Act::{ClearWord, EditWord, ForgetWord, Go, SaveWord};
        let tracks = [
            (Book::Hints, "Hints"),
            (Book::Rules, "Replacements"),
            (Book::Learned, "Learned"),
        ];
        for (i, (mode, label)) in tracks.into_iter().enumerate() {
            let (x, width) = [(23, 71), (104, 120), (233, 92)][i];
            let b = [x, 116, width, 32];
            let hot = self.add(c, b, Go(Page::Lexicon(mode)));
            if tab == mode {
                c.rect([x + 9, 149, width - 18, 2], 1, LIGHT);
            }
            c.middle(
                label,
                b,
                14,
                if tab == mode { 600 } else { 400 },
                if tab == mode || hot { WHITE } else { DIM },
            );
        }
        if tab != Book::Learned || !self.s.vocabulary {
            c.text("Vocabulary", [382, 116, 82, 33], 12, 500, DIM);
            self.switch(c, [470, 121, 43, 23], self.s.vocabulary, Toggle::Vocab);
        }
        if tab == Book::Learned {
            c.mark(Mark::Lock, 39, 190, 17, DIM);
            c.text("Learn on this PC", [60, 171, 287, 38], 15, 500, WHITE);
            self.switch(c, [470, 178, 43, 23], self.s.learn, Toggle::Learn);
        } else {
            if tab == Book::Rules {
                c.mark(Mark::Arrow, 246, 191, 16, DIM);
            }
            self.mark_button(
                c,
                [473, 171, 42, 40],
                if self.editing.is_some_and(|(book, _)| book == tab) {
                    Mark::Check
                } else {
                    Mark::Plus
                },
                SaveWord,
                false,
            );
        }
        let items = self.word_items(tab);
        let all = items.len();
        if self.offset >= all {
            self.offset = 0;
        }
        let local = self.s.local_terms();
        let route = if self.s.model.cloud() {
            self.s.model
        } else {
            Model::Mai
        };
        let cloud = self.s.cloud_terms(route);
        let no_query = tab == Book::Hints && self.word_inputs[0].is_empty();
        let presets = if no_query {
            self.s
                .dictionary
                .terms
                .iter()
                .filter(|word| !self.s.dictionary.personal(word))
                .count()
        } else {
            0
        };
        if presets > 0 {
            let disclosure = [
                24,
                if all == 0 { 230 } else { 550 },
                if all == 0 { 492 } else { 133 },
                if all == 0 { 41 } else { 33 },
            ];
            let rect = if all == 0 {
                disclosure
            } else {
                [383, 550, 133, 33]
            };
            let hot = self.add(c, rect, Act::ShowDefaults);
            if hot {
                c.rect(rect, 8, HOVER)
            }
            c.mark(
                if self.show_defaults {
                    Mark::Down
                } else {
                    Mark::Right
                },
                rect[0] + 14,
                rect[1] + rect[3] / 2,
                14,
                DIM,
            );
            let header = if self.show_defaults {
                "Hide built-ins".to_string()
            } else {
                format!("{presets} built-in")
            };
            c.text(
                &header,
                [rect[0] + 29, rect[1], rect[2] - 30, rect[3]],
                13,
                500,
                LIGHT,
            );
        }
        if all <= 3 && no_query && !self.show_defaults {
            let start = if all == 0 { 300 } else { 242 + all as i32 * 46 };
            c.text("Quick add", [29, start, 388, 30], 13, 500, DIM);
            let suggestions = SUGGESTIONS
                .iter()
                .enumerate()
                .filter(|(_, term)| {
                    !self
                        .s
                        .dictionary
                        .terms
                        .iter()
                        .any(|w| self.s.dictionary.personal(w) && w.eq_ignore_ascii_case(term))
                })
                .collect::<Vec<_>>();
            for (slot, (i, suggestion)) in suggestions.into_iter().enumerate() {
                let x = 25 + (slot % 3) as i32 * 166;
                let y = start + 38 + (slot / 3) as i32 * 46;
                let b = [x, y, 155, 37];
                let hot = self.add(c, b, Act::AddSuggestion(i));
                c.rect(b, 10, if hot { HOVER } else { INPUT });
                c.mark(Mark::Plus, x + 19, y + 18, 15, DIM);
                c.text(suggestion, [x + 36, y, 116, 37], 14, 500, LIGHT)
            }
        } else if all == 0 {
            c.mark(
                if tab == Book::Learned {
                    Mark::Book
                } else {
                    Mark::Plus
                },
                270,
                336,
                26,
                DIM,
            );
            c.middle(
                if tab == Book::Learned {
                    "Repeated spellings appear here"
                } else {
                    "Enter to add"
                },
                [45, 358, 450, 40],
                15,
                500,
                LIGHT,
            );
        }
        for (row, &i) in items.iter().skip(self.offset).take(7).enumerate() {
            let y = 224 + row as i32 * 46;
            let edit = tab != Book::Learned && self.add(c, [23, y, 445, 44], EditWord(i));
            if edit {
                c.rect([23, y, 445, 44], 10, HOVER)
            }
            match tab {
                Book::Hints => {
                    let word = &self.s.dictionary.terms[i];
                    c.text(word, [31, y, 353, 44], 15, 500, WHITE);
                    if edit && local.contains(word) {
                        c.mark(Mark::Device, 407, y + 22, 16, DIM)
                    }
                    if edit && cloud.contains(word) {
                        c.mark(Mark::Cloud, 446, y + 22, 16, DIM)
                    }
                }
                Book::Rules => {
                    if let Some((a, b)) = self.s.dictionary.replace.iter().nth(i) {
                        c.text(a, [31, y, 202, 44], 14, 400, LIGHT);
                        c.mark(Mark::Arrow, 246, y + 22, 15, DIM);
                        c.text(b, [276, y, 180, 44], 14, 500, WHITE);
                    }
                }
                Book::Learned => {
                    let word = &self.s.learned[i];
                    c.text(word, [31, y, 339, 44], 15, 500, WHITE);
                    let n = self
                        .history
                        .iter()
                        .take(50)
                        .filter(|e| e.spellings.contains(word))
                        .count();
                    c.text(&format!("{n} takes"), [398, y, 73, 44], 12, 400, DIM);
                }
            }
            let remove = self.add(c, [476, y + 4, 36, 36], ForgetWord(i));
            if remove || edit || tab == Book::Learned {
                c.mark(
                    Mark::Close,
                    494,
                    y + 22,
                    15,
                    if remove { WHITE } else { DIM },
                );
            }
            if row + 1 < (all - self.offset).min(7) {
                c.rect([30, y + 45, 478, 1], 0, EDGE);
            }
        }
        self.pager(c, 550, all, 7);
        if tab != Book::Learned {
            self.button(
                c,
                [24, 550, 111, 33],
                if self.word_draft.is_some() {
                    "Resume"
                } else {
                    "Edit all"
                },
                Go(Page::Words),
                false,
            );
        }
        if self.editing.is_some_and(|(book, _)| book == tab)
            || (tab != Book::Learned
                && !self.word_inputs[if tab == Book::Hints { 0 } else { 1 }].is_empty())
        {
            self.button(c, [406, 550, 110, 33], "Cancel", ClearWord, false);
        }
        if self.status.is_empty() && !self.active && self.hint().is_none() {
            if !self.s.vocabulary {
                c.text("Vocabulary off", [26, 606, 413, 37], 13, 400, DIM);
            } else if tab == Book::Hints {
                c.mark(Mark::Device, 36, 625, 15, DIM);
                let local_usage = if local.is_empty() && self.s.language != "en" {
                    "Whisper · Auto".to_string()
                } else {
                    format!("Whisper  {}", local.len())
                };
                c.text(&local_usage, [51, 606, 108, 37], 13, 400, DIM);
                c.mark(Mark::Cloud, 167, 625, 16, DIM);
                c.text(
                    &if cloud.is_empty() {
                        "Local rules".to_string()
                    } else {
                        format!(
                            "{}  {}",
                            if matches!(route, Model::Mai | Model::Mai25) {
                                "MAI"
                            } else {
                                "Cloud"
                            },
                            cloud.len()
                        )
                    },
                    [183, 606, 192, 37],
                    13,
                    400,
                    DIM,
                );
            } else {
                c.text(
                    if tab == Book::Rules {
                        "All models"
                    } else {
                        "Private to this PC"
                    },
                    [26, 606, 452, 37],
                    13,
                    400,
                    DIM,
                );
            }
        }
    }
    pub fn word_items(&self, tab: Book) -> Vec<usize> {
        let filter = match tab {
            Book::Hints => &self.word_inputs[0],
            Book::Rules => &self.word_inputs[1],
            Book::Learned => return (0..self.s.learned.len()).collect(),
        }
        .trim()
        .to_lowercase();
        let show = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        match tab {
            Book::Hints => {
                let mut personal = Vec::new();
                let mut defaults = Vec::new();
                for (i, word) in self.s.dictionary.terms.iter().enumerate() {
                    if !show(word) {
                        continue;
                    }
                    if self.s.dictionary.personal(word) {
                        personal.push(i)
                    } else if self.show_defaults || !filter.is_empty() {
                        defaults.push(i)
                    }
                }
                personal.extend(defaults);
                personal
            }
            Book::Rules => {
                let mut ids = Vec::new();
                let mut defaults = Vec::new();
                for (i, (a, b)) in self.s.dictionary.replace.iter().enumerate() {
                    if !(show(a) || show(b)) {
                        continue;
                    }
                    if talkty_core::CODING.replace.get(a) == Some(b) {
                        defaults.push(i)
                    } else {
                        ids.push(i)
                    }
                }
                ids.extend(defaults);
                ids
            }
            Book::Learned => unreachable!(),
        }
    }

    fn settings(&mut self, c: &mut Canvas) {
        use Act::{Apply, Choose, Go};
        use Page::*;
        let title = |c: &mut Canvas, t: &str| c.text(t, [24, 112, 482, 37], 19, 600, WHITE);
        let label = |c: &mut Canvas, y, t: &str| c.text(t, [26, y, 479, 23], 14, 600, LIGHT);
        match self.page {
            Settings => {
                self.row(c, 113, "Recording", &self.s.shortcut.clone(), Go(Audio));
                self.row(
                    c,
                    170,
                    "Delivery",
                    if self.s.paste {
                        "Paste at cursor"
                    } else if self.s.clipboard {
                        "Clipboard"
                    } else {
                        "History only"
                    },
                    Go(Behavior),
                );
                self.row(c, 227, "Speed", &format!("{:?}", self.s.backend), Go(Speed));
                self.row(
                    c,
                    284,
                    "Cloud",
                    if self.s.cloud_key.is_empty() {
                        "Add key"
                    } else {
                        "Key saved"
                    },
                    Go(Cloud),
                );
                self.row(
                    c,
                    341,
                    "Draft destination",
                    if self.pending == 0 {
                        "Hephaestus"
                    } else {
                        "Review saved drafts"
                    },
                    Go(Destination),
                );
                self.row(
                    c,
                    398,
                    "Windows permissions",
                    "Check access",
                    Go(Permissions),
                );
                self.row(c, 455, "General", "Startup and history", Go(General));
                self.button(c, [24, 543, 154, 38], "Quit", Act::Quit, false);
                c.mark(Mark::Exit, 50, 562, 16, DIM);
                self.button(c, [304, 543, 212, 38], "Setup and updates", Go(Help), false);
            }
            Speed => {
                title(c, "Local speed");
                self.row(
                    c,
                    161,
                    "Acceleration",
                    &format!("{:?}", self.s.backend),
                    Choose(Choice::Engine),
                );
                self.toggle(
                    c,
                    234,
                    "Faster finish",
                    "Transcribe locally during pauses",
                    self.s.early,
                    Toggle::Early,
                );
                self.toggle(
                    c,
                    304,
                    "Free GPU memory",
                    "Unload after 15 minutes idle",
                    self.s.unload,
                    Toggle::Unload,
                );
                self.toggle(
                    c,
                    374,
                    "Careful mode",
                    "Compare five local results. Slower.",
                    self.s.beam,
                    Toggle::Beam,
                );
                if self.cuda {
                    c.mark(Mark::Check, 41, 476, 19, GREEN);
                    c.text("CUDA pack installed", [65, 454, 402, 44], 14, 500, LIGHT);
                } else if self.downloading {
                    self.button(c, [24, 454, 216, 39], "Pause download", Act::Paused, false);
                } else {
                    self.button(
                        c,
                        [24, 454, 216, 39],
                        "Download CUDA pack",
                        Act::Download(None),
                        false,
                    );
                }
            }
            General => {
                title(c, "General");
                self.toggle(
                    c,
                    167,
                    "Windows startup",
                    "Run in the tray at sign-in",
                    self.login,
                    Toggle::Login,
                );
                self.toggle(
                    c,
                    238,
                    "Start hidden",
                    "When opening the executable",
                    self.s.start_minimized,
                    Toggle::Minimize,
                );
                c.rule(308);
                label(c, 334, "Local history");
                c.text("50 recent, plus starred", [26, 363, 470, 46], 14, 400, DIM);
                self.button(
                    c,
                    [24, 471, 240, 40],
                    "Clear unpinned history",
                    Act::Clear,
                    false,
                );
                c.mark(Mark::Trash, 47, 491, 18, DIM);
            }
            Permissions => {
                title(c, "Permissions");
                self.row(c, 160, "Microphone", &self.access[0].clone(), Act::Privacy);
                self.row(
                    c,
                    221,
                    "Recording shortcut",
                    &self.access[1].clone(),
                    Go(Audio),
                );
                self.row(c, 282, "Clipboard", &self.access[2].clone(), Go(Behavior));
                let data = self.access[3].clone();
                self.row(c, 343, "Encrypted storage", &data, Go(Permissions));
                c.text(
                    "Administrator windows require Ctrl + V.",
                    [26, 430, 480, 28],
                    14,
                    400,
                    DIM,
                );
                self.button(c, [24, 540, 146, 40], "Check again", Go(Permissions), false);
                self.button(
                    c,
                    [182, 540, 176, 40],
                    "Microphone settings",
                    Act::Privacy,
                    false,
                );
                self.button(
                    c,
                    [371, 540, 145, 40],
                    if self.test {
                        "Stop test"
                    } else if self.active {
                        "Mic in use"
                    } else {
                        "Test mic"
                    },
                    Act::Test,
                    true,
                )
            }
            Audio => {
                label(c, 133, "Record shortcut");
                let device = if self.s.microphone.is_empty() {
                    "System default"
                } else {
                    self.devices
                        .iter()
                        .find(|x| x.0 == self.s.microphone)
                        .map_or("Unavailable", |p| &p.1)
                }
                .to_string();
                self.row(c, 222, "Microphone", &device, Choose(Choice::Mic));
                self.toggle(
                    c,
                    288,
                    "Hold Ctrl + Alt + Space",
                    "Release to finish",
                    self.s.hold,
                    Toggle::Hold,
                );
                self.toggle(
                    c,
                    349,
                    "Lower playback",
                    "Fade back when you stop",
                    self.s.duck,
                    Toggle::Duck,
                );
                self.row(
                    c,
                    415,
                    "Playback level",
                    &format!("{}% of original", self.s.volume),
                    Choose(Choice::Volume),
                );
                self.toggle(
                    c,
                    482,
                    "Overlay near cursor",
                    "Off follows the active display",
                    self.s.near_cursor,
                    Toggle::Near,
                );
                self.button(
                    c,
                    [24, 548, 166, 39],
                    if self.test {
                        "Stop test"
                    } else if self.active {
                        "Mic in use"
                    } else {
                        "Test microphone"
                    },
                    Act::Test,
                    false,
                );
                self.button(c, [359, 167, 157, 42], "Save shortcut", Apply, true)
            }
            Behavior => {
                title(c, "Delivery");
                for (n, (name, hint, on, action)) in [
                    (
                        "Clipboard",
                        "Copy each result",
                        self.s.clipboard,
                        Toggle::Clipboard,
                    ),
                    (
                        "Auto-paste",
                        "Insert at the cursor",
                        self.s.paste,
                        Toggle::AutoPaste,
                    ),
                    (
                        "Paste last",
                        "Alt + Shift + Q in any editor",
                        self.s.paste_last,
                        Toggle::PasteLast,
                    ),
                    (
                        "Restore clipboard",
                        "Keep previous text after paste",
                        self.s.restore,
                        Toggle::Restore,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    self.toggle(c, 166 + n as i32 * 67, name, hint, on, action)
                }
            }
            Cloud => {
                label(c, 133, "OpenRouter key   ·   encrypted");
                self.row(
                    c,
                    219,
                    "Cloud backup",
                    self.s.backup.map_or("Off", |m| m.info().name),
                    Choose(Choice::Backup),
                );
                label(c, 282, "Prompt model");
                self.toggle(
                    c,
                    365,
                    "Prompting",
                    "Send text for a paid rewrite, including local dictation.",
                    self.s.prompting,
                    Toggle::Prompt,
                );
                self.toggle(
                    c,
                    416,
                    "Early cloud pass",
                    "May send audio before Stop and bill one extra request.",
                    self.s.cloud_early,
                    Toggle::CloudEarly,
                );
                self.row(
                    c,
                    467,
                    "Prompt planning",
                    match self.s.planning {
                        Planning::Off => "Off",
                        Planning::Hints => "Hints",
                        Planning::Full => "Skip if already clear",
                    },
                    Choose(Choice::Planning),
                );
                self.row(
                    c,
                    524,
                    "Fidelity check",
                    match self.s.fidelity {
                        Check::Off => "Off",
                        Check::Record => "Record only",
                        Check::Review => "Review",
                    },
                    Choose(Choice::Fidelity),
                );
                self.button(c, [402, 115, 114, 36], "Save", Apply, true)
            }
            Words => {
                label(c, 130, "Spelling hints");
                self.switch(c, [470, 125, 43, 23], self.s.vocabulary, Toggle::Vocab);
                label(c, 311, "Replacements   ·   heard = corrected");
                c.text(
                    "! keeps exact capitalization",
                    [24, 532, 328, 53],
                    12,
                    400,
                    DIM,
                );
                self.button(c, [356, 547, 70, 37], "Reset", Act::Reset, false);
                self.button(c, [435, 547, 81, 37], "Save", Apply, true)
            }
            Destination => {
                title(c, "Send the next dictation to");
                self.row(
                    c,
                    162,
                    "Regular dictation",
                    if self.s.paste {
                        "Paste at cursor"
                    } else {
                        "Clipboard or History"
                    },
                    Act::Cursor,
                );
                c.text(
                    "ADE drafts are staged for review. No agent turn is sent.",
                    [24, 218, 492, 36],
                    14,
                    400,
                    DIM,
                );
                if self.targets.is_empty() {
                    c.wrap(
                        "No connected drafts. Open a compatible Hephaestus workspace and refresh.",
                        [25, 283, 481, 74],
                        15,
                        LIGHT,
                    )
                }
                for n in 0..self.targets.len().saturating_sub(self.offset).min(4) {
                    let i = self.offset + n;
                    let t = self.targets[i].clone();
                    self.row(
                        c,
                        266 + n as i32 * 58,
                        t["workspaceName"].as_str().unwrap_or("?"),
                        t["targetName"].as_str().unwrap_or("?"),
                        Act::Destination(i),
                    )
                }
                self.pager(c, 509, self.targets.len(), 4);
                self.button(
                    c,
                    [24, 550, 127, 37],
                    "Refresh",
                    Go(Page::Destination),
                    false,
                );
                if self.pending > 0 {
                    self.button(
                        c,
                        [290, 550, 226, 37],
                        "Retry oldest saved draft",
                        Act::Resend,
                        false,
                    )
                }
            }
            Spell => {
                title(c, "Correct spelling");
                label(c, 163, "Heard");
                label(c, 253, "Replace with");
                c.text(
                    "Applies to future dictations",
                    [26, 368, 469, 36],
                    14,
                    400,
                    DIM,
                );
                self.button(c, [334, 538, 182, 41], "Save correction", Apply, true)
            }
            Help => {
                title(c, concat!("Talkty ", env!("CARGO_PKG_VERSION")));
                c.wrap("Select a model, place the cursor in any app and press your shortcut. Press it again to finish. Escape cancels before delivery.",[25,164,481,80],16,LIGHT);
                self.row(
                    c,
                    259,
                    "1    Choose a model",
                    self.s.model.info().name,
                    Go(Models(self.s.model.cloud())),
                );
                self.row(
                    c,
                    321,
                    "2    Check the mic",
                    &self.s.shortcut.clone(),
                    Go(Audio),
                );
                self.row(
                    c,
                    383,
                    "3    Import Talkty 1",
                    "Copy settings and history",
                    Act::Import,
                );
                c.wrap("Local speech stays on this PC. Cloud speech, prompting and optional checks use your OpenRouter account and may cost money.",[25,456,486,75],14,DIM);
                if self.update {
                    self.button(
                        c,
                        [24, 544, 188, 38],
                        "Open release page",
                        Act::OpenRelease,
                        false,
                    )
                } else {
                    self.button(
                        c,
                        [24, 544, 188, 38],
                        "Check for updates",
                        Act::CheckVersion,
                        false,
                    )
                }
                self.button(c, [337, 544, 179, 38], "Start using Talkty", Apply, true)
            }
            _ => {}
        }
    }
}

/// A frame contains no samples, profile, history or transcript.
pub struct Capsule<'a> {
    pub recording: bool,
    pub working: bool,
    pub seconds: u64,
    pub levels: &'a [f32; 32],
    pub motion: &'a Motion,
    pub warning: Option<(Mark, &'static str)>,
}
impl Capsule<'_> {
    pub fn overlay(&self, c: &mut Canvas) {
        c.capsule();
        if self.recording || self.working {
            let progress = if self.recording {
                0.
            } else {
                self.motion.progress_blend()
            };
            let clock = format!("{}:{:02}", self.seconds / 60, self.seconds % 60);
            c.middle(
                &clock,
                [17, 8, 47, 34],
                13,
                600,
                blend(WHITE, 0x888990, progress),
            );
            for i in 0..11 {
                let x = i as f32 - 5.;
                let envelope = 1. - 0.54 * (x / 5.).powi(2);
                if progress >= 1. && x.abs() > 2. {
                    continue;
                }
                let ix = 21 + i;
                let peak = self.levels[ix]
                    .max(self.levels[ix - 1] * 0.55)
                    .max(self.levels.get(ix + 1).copied().unwrap_or(0.) * 0.55)
                    .clamp(0., 1.);
                let wave = if self.motion.reduced {
                    0.5
                } else {
                    0.5 + 0.5 * (self.motion.phase * 5.24 - x * 0.72).cos()
                };
                let level = 2. + envelope * peak * 17.;
                let busy = if x.abs() <= 2. {
                    4. + (1. - 0.13 * x * x) * wave * 10.
                } else {
                    0.
                };
                let height = level + (busy - level) * progress;
                let color = blend(
                    blend(0x92939a, 0xfffcfa, (peak * 2.).min(1.)),
                    if x.abs() > 2. {
                        0x1d1e23
                    } else {
                        blend(0xa898dd, 0xe4ddff, wave)
                    },
                    progress,
                );
                c.level_bar(94. + x * (4.8 + progress * 0.8), 25., height, color)
            }
        } else if let Some((glyph, hint)) = self.warning {
            c.mark(glyph, 37, 25, 16, AMBER);
            c.middle(hint, [50, 8, 68, 34], 13, 600, WHITE);
        } else {
            c.mark(Mark::Check, 71, 25, 17, GREEN);
        }
    }
}
