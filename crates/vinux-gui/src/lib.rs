//! vinux-gui: the desktop app. It shows the doctor report for the machine it
//! runs on and keeps it current while headsets are plugged in and set up.

mod app;
mod style;
mod view;

pub use app::{App, Message};

/// Opens the vinux window and runs until it is closed.
pub fn run() -> iced::Result {
    iced::application(App::boot, App::update, App::view)
        .title("vinux")
        .theme(App::theme)
        .subscription(App::subscription)
        .window_size((980.0, 780.0))
        .antialiasing(true)
        .run()
}
