//! Visual design: palette and widget styles.

use iced::widget::{button, container};
use iced::{Background, Border, Color, Shadow, Theme, color};
use vinux_core::check::Status;
use vinux_core::doctor::Verdict;

pub const BG0: Color = color!(0x0b0d12); // window
pub const BG1: Color = color!(0x12151c); // cards
pub const BG2: Color = color!(0x191d27); // insets
pub const BG3: Color = color!(0x222835); // hover
pub const BORDER: Color = color!(0x262c39);
pub const TEXT: Color = color!(0xe8ecf2);
pub const TEXT_DIM: Color = color!(0x9aa4b4);
pub const TEXT_FAINT: Color = color!(0x687388);
pub const ACCENT: Color = color!(0x7c9cff);
pub const OK: Color = color!(0x3ddc97);
pub const INFO: Color = color!(0x5ab8ff);
pub const WARN: Color = color!(0xffc857);
pub const FAIL: Color = color!(0xff5c7a);
/// Colours that tell the devices in the live view apart, after `ACCENT`.
pub const TINT_2: Color = color!(0xffa06b);
pub const TINT_3: Color = color!(0x4fd8c8);
pub const TINT_4: Color = color!(0xd79bff);

pub const RADIUS: f32 = 12.0;

/// Badge label and colour of each status.
pub const fn status(status: Status) -> (&'static str, Color) {
    match status {
        Status::Pass => ("OK", OK),
        Status::Info => ("INFO", INFO),
        Status::Warn => ("WARN", WARN),
        Status::Fail => ("FAIL", FAIL),
    }
}

/// Colour of each verdict.
pub const fn verdict(verdict: Verdict) -> Color {
    match verdict {
        Verdict::NoHeadset => TEXT_FAINT,
        Verdict::Ready => OK,
        Verdict::NeedsAttention => WARN,
        Verdict::NotReady => FAIL,
    }
}

pub fn with_alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

pub fn theme() -> Theme {
    Theme::custom(
        "vinux",
        iced::theme::Palette {
            background: BG0,
            text: TEXT,
            primary: ACCENT,
            success: OK,
            warning: WARN,
            danger: FAIL,
        },
    )
}

// ---- containers ----------------------------------------------------------

pub fn window(_: &Theme) -> container::Style {
    container::Style { background: Some(BG0.into()), text_color: Some(TEXT), ..Default::default() }
}

pub fn card(_: &Theme) -> container::Style {
    container::Style {
        background: Some(BG1.into()),
        border: Border { color: BORDER, width: 1.0, radius: RADIUS.into() },
        text_color: Some(TEXT),
        ..Default::default()
    }
}

/// A card whose border picks up the colour of what it reports.
pub fn tinted_card(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |theme| container::Style {
        border: Border { color: with_alpha(tint, 0.45), width: 1.0, radius: RADIUS.into() },
        ..card(theme)
    }
}

/// A recessed block inside a card.
pub fn inset(_: &Theme) -> container::Style {
    container::Style {
        background: Some(BG2.into()),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 8.0.into() },
        text_color: Some(TEXT),
        ..Default::default()
    }
}

/// A small rounded label filled with a wash of its colour.
pub fn pill(tint: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(with_alpha(tint, 0.14).into()),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: radius.into() },
        text_color: Some(tint),
        ..Default::default()
    }
}

/// A solid disc, used as the verdict light.
pub fn dot(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(tint.into()),
        border: Border { color: with_alpha(tint, 0.25), width: 5.0, radius: 999.0.into() },
        ..Default::default()
    }
}

/// A small solid disc that says which colour a thing is drawn in.
pub fn swatch(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(tint.into()),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
        ..Default::default()
    }
}

/// The mark of one choice among several: filled when it is the one taken,
/// a ring that can be filled when it is not.
pub fn radio(taken: bool) -> impl Fn(&Theme) -> container::Style {
    let (fill, ring) = if taken { (ACCENT, ACCENT) } else { (Color::TRANSPARENT, TEXT_FAINT) };
    move |_| container::Style {
        background: Some(fill.into()),
        border: Border { color: ring, width: 1.5, radius: 999.0.into() },
        ..Default::default()
    }
}

pub fn divider(_: &Theme) -> container::Style {
    container::Style { background: Some(BORDER.into()), ..Default::default() }
}

/// The bar down the left of the window.
pub fn sidebar(_: &Theme) -> container::Style {
    container::Style {
        background: Some(BG1.into()),
        border: Border { color: BORDER, width: 0.0, radius: 0.0.into() },
        text_color: Some(TEXT),
        ..Default::default()
    }
}

// ---- buttons -------------------------------------------------------------

/// A button that fills its row and only shows a background when it matters.
fn row_button(background: Color, text_color: Color, border: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border { color: border, width: 1.0, radius: 8.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A place in the sidebar.
pub fn place(_: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Hovered | button::Status::Pressed => row_button(BG2, TEXT, Color::TRANSPARENT),
        button::Status::Active | button::Status::Disabled => {
            row_button(Color::TRANSPARENT, TEXT_DIM, Color::TRANSPARENT)
        }
    }
}

/// The place in the sidebar whose page is shown.
pub fn place_here(_: &Theme, _: button::Status) -> button::Style {
    row_button(BG3, TEXT, Color::TRANSPARENT)
}

/// One of several things to pick from.
pub fn choice(_: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Hovered | button::Status::Pressed => row_button(BG3, TEXT, with_alpha(ACCENT, 0.5)),
        button::Status::Active | button::Status::Disabled => row_button(BG2, TEXT, BORDER),
    }
}

/// The one that is picked.
pub fn choice_taken(_: &Theme, _: button::Status) -> button::Style {
    row_button(with_alpha(ACCENT, 0.12), TEXT, with_alpha(ACCENT, 0.6))
}

/// The button for what the screen is there to do.
pub fn primary(_: &Theme, status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Active => (ACCENT, BG0),
        button::Status::Hovered => (color!(0x9bb3ff), BG0),
        button::Status::Pressed => (color!(0x6a88e6), BG0),
        button::Status::Disabled => (BG2, TEXT_FAINT),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border { color: Color::TRANSPARENT, width: 1.0, radius: 8.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn tool(_: &Theme, status: button::Status) -> button::Style {
    let (background, text_color, border) = match status {
        button::Status::Active => (BG1, TEXT, BORDER),
        button::Status::Hovered => (BG3, TEXT, with_alpha(ACCENT, 0.5)),
        button::Status::Pressed => (BG2, TEXT, ACCENT),
        button::Status::Disabled => (BG1, TEXT_FAINT, BORDER),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border { color: border, width: 1.0, radius: 8.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}
