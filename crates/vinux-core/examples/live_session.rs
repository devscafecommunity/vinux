//! Writes a recorded live session that never happened, to try `vinux live`
//! and the app's live view without a headset or a runtime:
//!
//! ```sh
//! cargo run -p vinux-core --features fixture --example live_session > /tmp/session.jsonl
//! VINUX_REPLAY=/tmp/session.jsonl vinux live --window
//! ```

use vinux_core::{fixture, live};

fn main() {
    for record in fixture::live_session() {
        println!("{}", live::encode(&record));
    }
}
