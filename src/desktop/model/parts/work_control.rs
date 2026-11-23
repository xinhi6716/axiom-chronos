use crate::desktop::{
    i18n::{fill, translate, Lang, Table},
    model::{Run, RunStatus, Selection},
    theme::{self, Tokened as _, TypeSize},
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        dialog::DialogFooter,
        WindowExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

const RUNNING_ENTRY_HEIGHT_PX: f32 = 56.;
const ASK_WIDTH_PX: f32 = 420.;
pub const RUNNING_ENTRY_HEIGHT: Pixels = px(RUNNING_ENTRY_HEIGHT_PX);
const T: Table = &[
    ("About {}: ", "關於 {}："),
    ("goal {}", "目標 {}"),
    ("module {}", "模組 {}"),
    ("unit {}", "單元 {}"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primary {
    Send,
    /// Waiting on a usage limit: nothing can be said to claude, but the wish can be stopped.
    StopOnly,
    Resume,
    ResumeNow,
    AnotherWish,
}

/// What the text box is for in the current state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Hidden,
    Interjection,
    Reply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportOffer {
    Hidden,
    Ready,
    NotWritten,
}

/// Everything the bar offers for one state of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub primary: Option<Primary>,
    pub entry: Entry,
    pub stop: bool,
    pub open_folder: bool,
    pub report: ReportOffer,
    pub batch: bool,
    pub view_only: bool,
}

/// The design's Control bar table: one primary action per state, the rest quiet.
pub fn offer(status: RunStatus, hosted: bool, has_folder: bool, has_report: bool) -> Offer {
    let nothing = Offer {
        primary: None,
        entry: Entry::Hidden,
        stop: false,
        open_folder: false,
        report: ReportOffer::Hidden,
        batch: false,
        view_only: false,
    };
    match status {
        RunStatus::Active if hosted => Offer {
            primary: Some(Primary::Send),
            entry: Entry::Interjection,
            stop: true,
            ..nothing
        },
        RunStatus::Active => Offer { view_only: true, ..nothing },
        RunStatus::LimitWait if hosted => Offer {
            primary: Some(Primary::StopOnly),
            stop: true,
            ..nothing
        },
        RunStatus::LimitWait => Offer { view_only: true, ..nothing },
        RunStatus::Blocked | RunStatus::Interrupted => Offer {
            primary: Some(Primary::Resume),
            entry: Entry::Reply,
            open_folder: has_folder,
            ..nothing
        },
        RunStatus::Waiting => Offer {
            primary: Some(Primary::ResumeNow),
            batch: true,
            ..nothing
        },
        RunStatus::Done => Offer {
            primary: Some(Primary::AnotherWish),
            open_folder: has_folder,
            report: if has_report { ReportOffer::Ready } else { ReportOffer::NotWritten },
            ..nothing
        },
    }
}

/// What a person's message is about: the selected module or unit, and the goal it serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub goal: Option<SharedString>,
    pub module: SharedString,
    pub unit: Option<SharedString>,
}

/// The selected item of `run`, or `None` when nothing is selected or the selection is gone.
pub fn subject_of(run: &Run, selection: &Selection) -> Option<Subject> {
    let (module, unit) = match *selection {
        Selection::None => return None,
        Selection::Module(m) => (m, None),
        Selection::Unit(u) => {
            let unit = run.units.get(u)?;
            (unit.module, Some(unit.id.clone()))
        }
    };
    let found = run.modules.get(module)?;
    let goal = run.goals.iter().find(|g| g.modules.contains(&module)).map(|g| g.id.clone());
    Some(Subject { goal, module: found.id.clone(), unit })
}

/// The words that open the box, such as "About goal G1 · module m1 · unit a1: ". The engine is
/// not changed: the run sees them as the first words of the message.
pub fn address_line(subject: &Subject, lang: Lang) -> String {
    let part = |key: &'static str, id: &str| fill(translate(lang, T, key), &[id]);
    let mut parts = Vec::with_capacity(3);
    if let Some(goal) = &subject.goal {
        parts.push(part("goal {}", goal));
    }
    parts.push(part("module {}", &subject.module));
    if let Some(unit) = &subject.unit {
        parts.push(part("unit {}", unit));
    }
    fill(translate(lang, T, "About {}: "), &[&parts.join(" · ")])
}

pub fn address_text(subject: &Subject, cx: &App) -> String {
    address_line(subject, *cx.global::<Lang>())
}

pub fn clock(local_secs: i64) -> String {
    let day = local_secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

pub fn local_clock_at(secs: i64) -> String {
    clock(secs + i64::from(crate::base::clock::local_offset_secs(secs)))
}

pub fn now_clock() -> SharedString {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    local_clock_at(secs).into()
}

/// Call from a background task; spawning does not wait for the child process.
pub fn spawn_editor(program: &str, args: &[String]) -> bool {
    crate::base::proc::cmd(program).args(args).spawn().is_ok()
}

/// A question asked before something that cannot be taken back or would be a surprise.
pub struct Ask {
    pub title: &'static str,
    pub detail: &'static str,
    pub confirm: &'static str,
    pub back: &'static str,
    pub danger: bool,
    /// Which button Enter presses when the question appears.
    pub focus_confirm: bool,
}

/// Opens the question as a dialog. Escape and the back button leave without doing anything.
pub fn ask(question: Ask, window: &mut Window, cx: &mut App, confirmed: impl Fn(&mut Window, &mut App) + 'static) {
    let confirmed = Rc::new(confirmed);
    let confirm_focus = cx.focus_handle();
    let back_focus = cx.focus_handle();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let handle = if question.focus_confirm { &confirm_focus } else { &back_focus };
            handle.focus(window, cx);
        }
        let d = theme::density(cx);
        let confirmed = confirmed.clone();
        let muted = cx.tokens().muted;
        dialog
            .w(px(ASK_WIDTH_PX))
            .close_button(false)
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .entrance(crate::desktop::motion::DIALOG_ENTRANCE)
            .title(question.title)
            .child(crate::desktop::components::DialogFrame::new("ask-frame", &cx.tokens()).child(crate::desktop::motion::settle_in("ask-detail", div().text_size(theme::font(d, TypeSize::Body)).text_color(muted).child(question.detail))))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("ask-back")
                            .label(question.back)
                            .track_focus(&back_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("ask-confirm")
                            .map(|b| if question.danger { b.danger() } else { theme::gold_leaf(b, &cx.tokens()) })
                            .label(question.confirm)
                            .track_focus(&confirm_focus)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                confirmed(window, cx);
                            }),
                    ),
            )
    });
}
