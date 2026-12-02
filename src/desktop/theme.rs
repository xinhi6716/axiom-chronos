//! Design tokens. Every color a screen uses comes from here, so both themes stay consistent.
use super::model::{CheckStatus, LogLevel, Phase, RunStatus, UnitState};
use super::motion::mix;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{theme::ThemeToken, Theme, ThemeMode as KitThemeMode};
use gpui_kit::*;

#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub canvas: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub gold: Hsla,
    pub ok: Hsla,
    pub run: Hsla,
    pub review: Hsla,
    pub fail: Hsla,
    pub idle: Hsla,
    /// Chart lines and dividers: visible only as structure, never as text.
    pub orbit: Hsla,
}

impl Global for Tokens {}

/// Colour and geometry tokens for the superswitch artwork.
pub(crate) mod superswitch_art {
    pub const ZERO: f32 = 0.0;
    pub const GLASS_STROKE: f32 = 1.15;
    pub const ALPHA_0_0: f32 = 0.0;
    pub const ALPHA_0_08: f32 = 0.08;
    pub const ALPHA_0_10: f32 = 0.10;
    pub const ALPHA_0_12: f32 = 0.12;
    pub const ALPHA_0_18: f32 = 0.18;
    pub const ALPHA_0_22: f32 = 0.22;
    pub const ALPHA_0_25: f32 = 0.25;
    pub const ALPHA_0_35: f32 = 0.35;
    pub const ALPHA_0_45: f32 = 0.45;
    pub const ALPHA_0_5: f32 = 0.5;
    pub const ALPHA_0_6: f32 = 0.6;
    pub const ALPHA_0_7: f32 = 0.7;
    pub const ALPHA_0_75: f32 = 0.75;
    pub const ALPHA_0_8: f32 = 0.8;
    pub const ALPHA_0_92: f32 = 0.92;
    pub const ALPHA_1_0: f32 = 1.0;
}


/// Explicit application theme, independent of the component library's mode type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub fn tokens(self) -> Tokens {
        match self {
            Self::Light => LIGHT,
            Self::Dark => DARK,
        }
    }
}

impl From<KitThemeMode> for ThemeMode {
    fn from(mode: KitThemeMode) -> Self {
        match mode {
            KitThemeMode::Light => Self::Light,
            KitThemeMode::Dark => Self::Dark,
        }
    }
}

impl From<ThemeMode> for KitThemeMode {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::Light,
            ThemeMode::Dark => Self::Dark,
        }
    }
}

#[cfg(test)]
mod accept;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    #[default]
    Comfortable,
    Dense,
}

impl Global for Density {}

pub fn density(cx: &App) -> Density {
    cx.try_global::<Density>().copied().unwrap_or_default()
}

pub fn set_density(d: Density, cx: &mut App) {
    cx.set_global(d);
    cx.refresh_windows();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step { Xs, Sm, Md, Lg, Xl, Xxl }

pub fn space(d: Density, s: Step) -> Pixels {
    let values = match d {
        Density::Comfortable => [4., 8., 12., 16., 24., 32.],
        Density::Dense => [2., 4., 8., 12., 16., 24.],
    };
    px(values[s as usize])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeSize { Caption, Body, Label, Title, Heading, Display }

pub fn font(d: Density, s: TypeSize) -> Pixels {
    let values = match d {
        Density::Comfortable => [12., 13., 12., 15., 20., 28.],
        Density::Dense => [12., 12., 12., 14., 18., 24.],
    };
    px(values[s as usize])
}

pub fn row_height(d: Density) -> Pixels {
    px(match d { Density::Comfortable => 36., Density::Dense => 28. })
}

/// Visual measurements and colours for the celestial ornaments.
pub(crate) mod ornament_tokens {
    use gpui_kit::{px, Hsla, Pixels};

    pub const TRANSPARENT: f32 = 0.0;
    pub const BACKDROP_EDGE: f32 = 0.3;
    pub const BACKDROP_BOTTOM: f32 = 0.5;
    pub const BACKDROP_DARK_ALPHA: f32 = 0.16;
    pub const BACKDROP_LIGHT_ALPHA: f32 = 0.12;
    pub const DIVIDER_LINE_HEIGHT: Pixels = px(1.0);
    pub const DIAMETER_FACTOR: f32 = 2.0;
    pub const RUNNING_ALPHA: f32 = 0.95;
    pub const RUNNING_ALPHA_RANGE: f32 = 0.45;
    pub const BODY_ALPHA: f32 = 0.7;
    pub const HALVE: f32 = 2.0;
    pub const VIGNETTE_SHADE: Hsla = super::hex(0x000000);
    pub const ARC_CENTER: f32 = 2.0;
    pub const ARC_WIDTH: f32 = 0.46;
    pub const ARC_TOP: f32 = 0.12;
    pub const ARC_HEIGHT: f32 = 0.75;
    pub const ARC_ELEMENT_HEIGHT: Pixels = px(8.0);
    pub const GOLD_GLOW_ALPHA: f32 = 0.24;
    pub const GOLD_GLOW_BLUR: Pixels = px(12.0);
    pub const GOLD_GLOW_SPREAD: Pixels = px(0.0);
    pub const HOURGLASS_DASH_Y: f32 = 0.75;
    pub const HOURGLASS_DASH_ALPHA: f32 = 0.4;
    pub const HOURGLASS_BAR_LEFT: f32 = 0.22;
    pub const HOURGLASS_BAR_RIGHT: f32 = 0.78;
}

/// Measurements for the drawn fields of the wish launch's constellation and the memory graph.
pub(crate) mod field_tokens {
    use gpui_kit::{px, Pixels};

    /// Halves a side to centre a mark on its point.
    pub const HALVE: f32 = 2.0;
    /// Full opacity, from which a fade or a settle is taken away.
    pub const OPAQUE: f32 = 1.0;
    pub const TRANSPARENT: f32 = 0.0;
    /// The stroke of the constellation's lines.
    pub const HAIRLINE: f32 = 1.0;
    /// A launch particle's opacity far from its star and once gathered into it.
    pub const SPARK_ALPHA_FAR: f32 = 0.35;
    pub const SPARK_ALPHA_NEAR: f32 = 0.9;
    /// The stamp on the list row of the memory being read.
    pub const OPEN_MARK: Pixels = px(2.0);
}

/// Measurements of the Paper page's two columns.
pub(crate) mod paper_tokens {
    use gpui_kit::{px, Pixels};

    /// The form column's share of the width while the form is the task: at setup, or in a compact window.
    pub const FORM_SHARE_WIDE: f32 = 0.6;
    /// The form column's share once the side column follows a run.
    pub const FORM_SHARE: f32 = 0.4;
    /// The line height of Body text in the side column.
    pub const SIDE_BODY_LINE_HEIGHT: Pixels = px(20.);
}

/// Controls and buttons: right angles, softened by a hair (PB-61, Vienna Secession).
pub const RADIUS: Pixels = px(2.);
/// Large panels and cards.
pub const RADIUS_CARD: Pixels = px(2.);
/// Tags and seals: square.
pub const RADIUS_SMALL: Pixels = px(0.);
pub const TARGET_MIN: Pixels = px(28.);
pub const READ_WIDTH: Pixels = px(720.);
/// The navigation rail along the window's left edge, in pixels.
pub const RAIL_WIDTH: f32 = 80.0;
pub const WIDE_BREAKPOINT: Pixels = px(1400.);

pub fn columns_for(width: Pixels) -> usize {
    if width >= WIDE_BREAKPOINT { 2 } else { 1 }
}

fn shadow_level(level: f32) -> f32 {
    if level.is_nan() { 0. } else { level.clamp(0., 1.) }
}

pub fn lift_shadow(t: &Tokens, level: f32) -> Vec<BoxShadow> {
    let level = shadow_level(level);
    if level == 0. { return Vec::new(); }
    let alpha = if t.surface.l < 0.5 { 0.35 } else { 0.18 };
    vec![BoxShadow {
        color: Hsla { h: 0., s: 0., l: 0., a: alpha * level },
        offset: point(px(0.), px(4. * level)),
        blur_radius: px(12. * level),
        spread_radius: px(0.),
        inset: false,
    }]
}

pub fn selection_glow(t: &Tokens, level: f32) -> Vec<BoxShadow> {
    let level = shadow_level(level);
    if level == 0. { return Vec::new(); }
    vec![BoxShadow {
        color: t.gold.opacity(0.3 * level),
        offset: Point::default(),
        blur_radius: px(12. * level),
        spread_radius: px(2. * level),
        inset: false,
    }]
}

pub fn focus_ring(t: &Tokens) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: t.gold,
        offset: Point::default(),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Normal,
    Hover,
    Pressed,
}

pub struct GoldLeaf {
    pub top: Hsla,
    pub bottom: Hsla,
    pub highlight: Hsla,
    pub label: Hsla,
}

// Aged pigments, dark enough to read on parchment and light enough to read on the night sky.
const MODULE_HUES: [u32; 10] = [
    0x53947c, 0xbc7379, 0x6589bc, 0x907dbc, 0xb67948, 0x9a8644, 0x47929b, 0xb96f9a, 0x7c8f4c, 0x76889c,
];

// Vienna Secession at night: ink ground, paper type, gold kept for the stamp.
const DARK: Tokens = Tokens {
    canvas: INK,
    surface: hex(0x1a1917),
    raised: hex(0x23211e),
    border: hex(0x3b3731),
    text: PAPER,
    muted: hex(0xb0a99c),
    gold: STAMP_GOLD,
    ok: hex(0x7cc4a4),
    run: hex(0x8fb8de),
    review: hex(0xe0a458),
    fail: hex(0xe58a76),
    idle: hex(0x7d776c),
    orbit: hex(0x4a453d),
};

// The same order printed by day: paper ground and ink type; gold deepens to stay readable as ink.
const LIGHT: Tokens = Tokens {
    canvas: PAPER,
    surface: hex(0xf7f4ec),
    raised: hex(0xfcfbf7),
    border: hex(0xd3cbbb),
    text: INK,
    muted: hex(0x5c564b),
    gold: hex(0x7a5a14),
    ok: hex(0x2c7259),
    run: hex(0x2f5f8f),
    review: hex(0x96590f),
    fail: hex(0xad3d2b),
    idle: hex(0x8a8270),
    orbit: hex(0xc8bfae),
};

/// The ink of the Secession print: the dark ground and the light theme's type.
pub const INK: Hsla = hex(0x121110);
/// The paper of the Secession print: the light ground and the dark theme's type.
pub const PAPER: Hsla = hex(0xf2ede2);
/// The stamp gold, kept for the primary action, the active nav mark, seals and the chosen step.
pub const STAMP_GOLD: Hsla = hex(0xc99a2e);

const fn hex(rgb: u32) -> Hsla {
    // Const conversion from sRGB to HSLA, because `gpui::rgb` is not const.
    let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
    let b = (rgb & 0xff) as f32 / 255.0;
    let max = if r > g { if r > b { r } else { b } } else if g > b { g } else { b };
    let min = if r < g { if r < b { r } else { b } } else if g < b { g } else { b };
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return Hsla { h: 0.0, s: 0.0, l, a: 1.0 };
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Hsla { h: h / 6.0, s, l, a: 1.0 }
}

/// Both themes' tokens, for tests elsewhere that check a rule in each.
#[cfg(test)]
pub fn both() -> [Tokens; 2] {
    [DARK, LIGHT]
}

/// The night tokens, whatever the theme: the launch always opens in darkness.
pub fn night() -> Tokens {
    DARK
}

pub fn module_color(index: usize) -> Hsla {
    rgb(MODULE_HUES[index % MODULE_HUES.len()]).into()
}

pub trait Tokened {
    fn tokens(&self) -> Tokens;
}

impl Tokened for App {
    fn tokens(&self) -> Tokens {
        *self.global::<Tokens>()
    }
}

impl Tokens {
    pub fn rail_ink(&self, lit: f32) -> Hsla {
        mix(self.muted, self.gold, lit)
    }

    /// The stamp: a flat gold field with ink type in both themes.
    pub fn gold_leaf(&self, press: Press) -> GoldLeaf {
        let (top, bottom) = match press {
            Press::Normal => (mix(STAMP_GOLD, PAPER, 0.08), STAMP_GOLD),
            Press::Hover => (mix(STAMP_GOLD, PAPER, 0.16), mix(STAMP_GOLD, PAPER, 0.08)),
            Press::Pressed => (mix(STAMP_GOLD, INK, 0.10), STAMP_GOLD),
        };
        GoldLeaf { top, bottom, highlight: mix(STAMP_GOLD, PAPER, 0.35), label: INK }
    }

    pub fn unit(&self, state: UnitState) -> Hsla {
        match state {
            UnitState::Pending => self.idle,
            UnitState::Running => self.run,
            UnitState::Built => self.review,
            UnitState::Verified => self.ok,
            UnitState::Failed => self.fail,
        }
    }

    pub fn phase(&self, phase: Phase) -> Hsla {
        match phase {
            Phase::Waiting | Phase::Skipped => self.idle,
            Phase::Running => self.run,
            Phase::Done => self.ok,
            Phase::Failed => self.fail,
        }
    }

    pub fn status(&self, status: RunStatus) -> Hsla {
        match status {
            RunStatus::Active => self.run,
            RunStatus::Waiting | RunStatus::LimitWait => self.review,
            RunStatus::Interrupted | RunStatus::Blocked => self.fail,
            RunStatus::Done => self.ok,
        }
    }

    /// The status color of a run: an ending that was not verified is never drawn as a success.
    pub fn outcome(&self, status: RunStatus, verified_end: bool) -> Hsla {
        if status == RunStatus::Done && !verified_end {
            self.review
        } else {
            self.status(status)
        }
    }

    pub fn log(&self, level: LogLevel) -> Hsla {
        match level {
            LogLevel::Info => self.muted,
            LogLevel::Ok => self.ok,
            LogLevel::Warn => self.review,
            LogLevel::Error => self.fail,
        }
    }

    pub fn check(&self, status: CheckStatus) -> Hsla {
        match status {
            CheckStatus::Ok => self.ok,
            CheckStatus::Warn => self.review,
            CheckStatus::Fail => self.fail,
        }
    }
}

fn leaf_gradient(leaf: &GoldLeaf) -> Background {
    linear_gradient(180.0, linear_color_stop(leaf.top, 0.0), linear_color_stop(leaf.bottom, 1.0))
}

pub(crate) struct PrimaryTokens {
    normal: ThemeToken,
    hover: ThemeToken,
    pressed: ThemeToken,
    foreground: Hsla,
}

pub(crate) fn primary_tokens(t: &Tokens) -> PrimaryTokens {
    let token = |press| {
        let leaf = t.gold_leaf(press);
        ThemeToken::new(mix(leaf.top, leaf.bottom, 0.5), leaf_gradient(&leaf))
    };
    PrimaryTokens {
        normal: token(Press::Normal),
        hover: token(Press::Hover),
        pressed: token(Press::Pressed),
        foreground: t.gold_leaf(Press::Normal).label,
    }
}

/// Restyle the existing button, retaining its identity and behavior. The primary theme
/// supplies the state gradients; the kit derives disabled colors from its normal primary
/// background because Button does not expose its disabled state or a disabled color hook.
pub fn gold_leaf(button: Button, t: &Tokens) -> Button {
    let leaf = t.gold_leaf(Press::Normal);
    // Button replays instance styles after its disabled foreground, so text_color here
    // would override the kit's disabled style; the theme supplies the label instead.
    button
        .primary()
        .border_0()
        .border_t_1()
        .border_color(leaf.highlight)
}

/// The interface font on Windows. The kit's default, `.SystemUIFont`, resolves to the system's
/// icon-title font, which on Chinese Windows is Microsoft JhengHei UI. That font has no glyph for
/// characters such as the subscript in "HfO₂", and at semibold and bold weights gpui draws the
/// fallback glyph DirectWrite substitutes for them as the wrong character. Segoe UI has those
/// glyphs, and Chinese text still falls back to the system's Chinese font for the user's locale.
#[cfg(windows)]
pub const UI_FONT: Option<&str> = Some("Segoe UI");
#[cfg(not(windows))]
pub const UI_FONT: Option<&str> = None;

/// Applies a mode to both the component library's theme and our tokens.
pub fn apply(mode: impl Into<ThemeMode>, window: Option<&mut Window>, cx: &mut App) {
    let mode = mode.into();
    Theme::change(KitThemeMode::from(mode), window, cx);
    let t = mode.tokens();
    cx.set_global(t);
    Theme::update(cx, |theme| {
        if let Some(font) = UI_FONT {
            theme.font_family = font.into();
        }
        theme.background = t.canvas;
        theme.foreground = t.text;
        theme.border = t.border;
        theme.input = t.border;
        theme.muted = t.raised;
        theme.muted_foreground = t.muted;
        theme.popover = t.raised;
        theme.popover_foreground = t.text;
        theme.primary = t.gold;
        theme.primary_hover = t.gold.opacity(0.9);
        theme.primary_active = t.gold.opacity(0.8);
        theme.primary_foreground = t.canvas;
        let primary = primary_tokens(&t);
        theme.button_primary = primary.normal.color;
        theme.button_primary_hover = primary.hover.color;
        theme.button_primary_active = primary.pressed.color;
        theme.button_primary_foreground = primary.foreground;
        theme.tokens.button_primary = primary.normal;
        theme.tokens.button_primary_hover = primary.hover;
        theme.tokens.button_primary_active = primary.pressed;
        theme.success = t.ok;
        theme.warning = t.review;
        theme.danger = t.fail;
        theme.info = t.run;
        theme.ring = t.gold;
        theme.caret = t.gold;
        theme.selection = t.gold.opacity(0.3);
        theme.sidebar = t.surface;
        theme.sidebar_foreground = t.text;
        theme.sidebar_border = t.border;
        theme.sidebar_accent = t.raised;
        theme.sidebar_accent_foreground = t.text;
        theme.sidebar_primary = t.gold;
        theme.sidebar_primary_foreground = t.canvas;
        theme.accent = t.raised;
        theme.accent_foreground = t.text;
        theme.list_hover = t.raised;
        theme.list_active = t.raised;
        theme.list_active_border = t.gold;
        // Dialogs fade in and out quickly; their content settles with the app's own spring.
        theme.motion.duration_normal = super::motion::Pace::Close.duration();
    });
}

#[cfg(test)]
pub(super) mod tests {
    // Named imports: a glob would bring in gpui's own `test` macro.
    use super::{hex, linear_color_stop, linear_gradient, mix, module_color, primary_tokens, Hsla, Press, Rgba, DARK, INK, LIGHT, MODULE_HUES, STAMP_GOLD};

    // Unicode 17.0 Emoji_Presentation ranges, with adjacent ranges merged.
    // https://www.unicode.org/Public/17.0.0/ucd/emoji/emoji-data.txt
    const EMOJI_PRESENTATION: &[(u32, u32)] = &[
        (0x231A, 0x231B),
        (0x23E9, 0x23EC),
        (0x23F0, 0x23F0),
        (0x23F3, 0x23F3),
        (0x25FD, 0x25FE),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x267F, 0x267F),
        (0x2693, 0x2693),
        (0x26A1, 0x26A1),
        (0x26AA, 0x26AB),
        (0x26BD, 0x26BE),
        (0x26C4, 0x26C5),
        (0x26CE, 0x26CE),
        (0x26D4, 0x26D4),
        (0x26EA, 0x26EA),
        (0x26F2, 0x26F3),
        (0x26F5, 0x26F5),
        (0x26FA, 0x26FA),
        (0x26FD, 0x26FD),
        (0x2705, 0x2705),
        (0x270A, 0x270B),
        (0x2728, 0x2728),
        (0x274C, 0x274C),
        (0x274E, 0x274E),
        (0x2753, 0x2755),
        (0x2757, 0x2757),
        (0x2795, 0x2797),
        (0x27B0, 0x27B0),
        (0x27BF, 0x27BF),
        (0x2B1B, 0x2B1C),
        (0x2B50, 0x2B50),
        (0x2B55, 0x2B55),
        (0x1F004, 0x1F004),
        (0x1F0CF, 0x1F0CF),
        (0x1F18E, 0x1F18E),
        (0x1F191, 0x1F19A),
        (0x1F1E6, 0x1F1FF),
        (0x1F201, 0x1F201),
        (0x1F21A, 0x1F21A),
        (0x1F22F, 0x1F22F),
        (0x1F232, 0x1F236),
        (0x1F238, 0x1F23A),
        (0x1F250, 0x1F251),
        (0x1F300, 0x1F320),
        (0x1F32D, 0x1F335),
        (0x1F337, 0x1F37C),
        (0x1F37E, 0x1F393),
        (0x1F3A0, 0x1F3CA),
        (0x1F3CF, 0x1F3D3),
        (0x1F3E0, 0x1F3F0),
        (0x1F3F4, 0x1F3F4),
        (0x1F3F8, 0x1F43E),
        (0x1F440, 0x1F440),
        (0x1F442, 0x1F4FC),
        (0x1F4FF, 0x1F53D),
        (0x1F54B, 0x1F54E),
        (0x1F550, 0x1F567),
        (0x1F57A, 0x1F57A),
        (0x1F595, 0x1F596),
        (0x1F5A4, 0x1F5A4),
        (0x1F5FB, 0x1F64F),
        (0x1F680, 0x1F6C5),
        (0x1F6CC, 0x1F6CC),
        (0x1F6D0, 0x1F6D2),
        (0x1F6D5, 0x1F6D8),
        (0x1F6DC, 0x1F6DF),
        (0x1F6EB, 0x1F6EC),
        (0x1F6F4, 0x1F6FC),
        (0x1F7E0, 0x1F7EB),
        (0x1F7F0, 0x1F7F0),
        (0x1F90C, 0x1F93A),
        (0x1F93C, 0x1F945),
        (0x1F947, 0x1F9FF),
        (0x1FA70, 0x1FA7C),
        (0x1FA80, 0x1FA8A),
        (0x1FA8E, 0x1FAC6),
        (0x1FAC8, 0x1FAC8),
        (0x1FACD, 0x1FADC),
        (0x1FADF, 0x1FAEA),
        (0x1FAEF, 0x1FAF8),
    ];

    pub(in crate::desktop) fn assert_monochrome(glyphs: &[&str]) {
        let emoji: Vec<_> = glyphs
            .iter()
            .flat_map(|text| text.chars())
            .filter(|&ch| {
                let code = u32::from(ch);
                ch == '\u{fe0f}'
                    || EMOJI_PRESENTATION
                        .iter()
                        .any(|&(first, last)| (first..=last).contains(&code))
            })
            .collect();
        assert!(
            emoji.is_empty(),
            "default emoji or emoji selector: {emoji:?}"
        );

        #[cfg(windows)]
        {
            use gpui_kit::{font, platform, px, FontRun};

            let fonts = platform::current_platform(true).text_system();
            let family = super::UI_FONT.expect("Windows theme font");
            let font_id = fonts
                .font_id(&font(family))
                .expect("resolve Windows theme font");
            for &text in glyphs {
                let line = fonts.layout_line(
                    text,
                    px(13.),
                    &[FontRun {
                        len: text.len(),
                        font_id,
                    }],
                );
                let shaped: Vec<_> = line.runs.iter().flat_map(|run| &run.glyphs).collect();
                assert!(
                    !shaped.is_empty(),
                    "{text:?} has no shaped glyph in {family}"
                );
                assert!(
                    shaped
                        .iter()
                        .all(|glyph| glyph.id.0 != 0 && !glyph.is_emoji),
                    "{text:?} did not resolve to monochrome text in {family} or its system fallback"
                );
            }
        }
    }

    fn luminance(c: Hsla) -> f32 {
        let c = Rgba::from(c);
        let line = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * line(c.r) + 0.7152 * line(c.g) + 0.0722 * line(c.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn gold_leaf_labels_meet_aa_at_every_stop() {
        for t in [DARK, LIGHT] {
            for press in [Press::Normal, Press::Hover, Press::Pressed] {
                let leaf = t.gold_leaf(press);
                for bg in [leaf.top, leaf.bottom, mix(leaf.top, leaf.bottom, 0.5)] {
                    let ratio = contrast(leaf.label, bg);
                    assert!(ratio >= 4.5, "{press:?} label {:?} on {bg:?}: {ratio}", leaf.label);
                }
            }
        }
    }

    #[test]
    fn rail_ink_is_visible_on_surface() {
        for t in [DARK, LIGHT] {
            for lit in [0.0, 0.5, 1.0] {
                let ratio = contrast(t.rail_ink(lit), t.surface);
                assert!(ratio >= 3.0, "lit {lit} on {:?}: {ratio}", t.surface);
            }
        }
    }

    #[test]
    fn contrast_rejects_a_low_contrast_pair() {
        assert!(contrast(DARK.gold, DARK.text) < 4.5);
        assert!(contrast(hex(0x000000), hex(0xffffff)) > 4.5);
    }

    #[test]
    fn primary_tokens_are_the_stamp_gold_in_both_themes() {
        for t in [DARK, LIGHT] {
            let primary = primary_tokens(&t);
            let tokens = [primary.normal, primary.hover, primary.pressed];
            for (token, press) in tokens.into_iter().zip([Press::Normal, Press::Hover, Press::Pressed]) {
                let leaf = t.gold_leaf(press);
                assert_eq!(token.color, mix(leaf.top, leaf.bottom, 0.5));
                assert!((token.color.h - STAMP_GOLD.h).abs() <= 0.01, "{press:?} stays gold: {:?}", token.color);
                assert!((token.color.l - STAMP_GOLD.l).abs() <= 0.06, "{press:?} stays near the stamp: {:?}", token.color);
                assert_eq!(token.background, linear_gradient(180.0,
                    linear_color_stop(leaf.top, 0.0), linear_color_stop(leaf.bottom, 1.0)));
            }
            assert_eq!(t.gold_leaf(Press::Normal).bottom, STAMP_GOLD, "the stamp rests on #C99A2E");
            assert_ne!(primary.normal.color, primary.hover.color);
            assert_ne!(primary.hover.color, primary.pressed.color);
            assert_eq!(primary.foreground, INK);
        }
    }

    #[test]
    fn the_secession_palette_is_ink_paper_and_stamp_gold() {
        let rgb = |c: Hsla| { let c = Rgba::from(c); [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8) };
        assert_eq!(rgb(DARK.canvas), [0x12, 0x11, 0x10], "dark ground is ink");
        assert_eq!(rgb(DARK.text), [0xf2, 0xed, 0xe2], "dark type is paper");
        assert_eq!(rgb(DARK.gold), [0xc9, 0x9a, 0x2e], "gold is the stamp");
        assert_eq!(rgb(LIGHT.canvas), [0xf2, 0xed, 0xe2], "light ground is paper");
        assert_eq!(rgb(LIGHT.text), [0x12, 0x11, 0x10], "light type is ink");
        assert_eq!(rgb(STAMP_GOLD), [0xc9, 0x9a, 0x2e]);
    }

    #[test]
    fn text_meets_aa_on_every_background_in_both_themes() {
        for t in [DARK, LIGHT] {
            for bg in [t.canvas, t.surface, t.raised] {
                for fg in [t.text, t.muted, t.gold, t.ok, t.run, t.review, t.fail] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {}", contrast(fg, bg));
                }
            }
        }
    }

    #[test]
    fn orbit_lines_are_visible_structure_that_never_competes_with_text() {
        for t in [DARK, LIGHT] {
            for bg in [t.canvas, t.surface, t.raised] {
                let c = contrast(t.orbit, bg);
                assert!((1.4..3.0).contains(&c), "orbit on {bg:?}: {c}");
            }
        }
    }

    #[test]
    fn state_marks_and_module_colors_stay_visible_in_both_themes() {
        for t in [DARK, LIGHT] {
            for bg in [t.canvas, t.surface, t.raised] {
                assert!(contrast(t.idle, bg) >= 3.0, "idle on {bg:?}: {}", contrast(t.idle, bg));
            }
            for i in 0..MODULE_HUES.len() {
                assert!(contrast(module_color(i), t.canvas) >= 3.0, "module {i}");
            }
        }
    }
}
