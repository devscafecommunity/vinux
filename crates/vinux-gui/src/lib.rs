//! vinux-gui: the desktop app. It shows the doctor report for the machine it
//! runs on and keeps it current while headsets are plugged in and set up.

mod app;
mod feed;
mod live;
mod session;
mod style;
mod view;
mod wayvr;

pub use app::{App, Message, Page, Start};

/// Opens the vinux window on `start` and runs until it is closed.
pub fn run(start: Start) -> iced::Result {
    iced::application(move || App::boot(start), App::update, App::view)
        .title("vinux")
        .theme(App::theme)
        .subscription(App::subscription)
        .window_size((1100.0, 800.0))
        .antialiasing(true)
        .run()
}
