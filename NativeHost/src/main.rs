//! YouTubeDiscordPresence Native Messaging Host — entry point only.
//!
//! All behaviour lives in the library modules; see `lib.rs` and
//! `docs/architecture.md`. This file only wires stdin/stdout, constructs
//! the presence manager, runs the message loop, and exits.

use std::io::{self, Write};
use std::process;

use youtube_discord_presence_host::app;
use youtube_discord_presence_host::discord::{error_message, PresenceManager};
use youtube_discord_presence_host::native_messaging::{read_loop, write_message};

fn main() {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let mut manager = PresenceManager::new();

    let result = read_loop(&mut stdin, |message| {
        app::dispatch(&message, &mut manager, &mut stdout)
    });

    manager.shutdown();

    if let Err(e) = result {
        eprintln!("[ytdp-host] native messaging stream ended: {e}");
        // Best-effort notice; the browser already treats a closed or
        // broken host pipe as "desktop component not installed".
        let _ = write_message(
            &mut stdout,
            &error_message("FATAL_RUNTIME_ERROR", Some(&e.to_string())),
        );
        let _ = stdout.flush();
        process::exit(1);
    }
}
