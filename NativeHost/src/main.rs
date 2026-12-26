//! YouTubeDiscordPresence Native Messaging Host — entry point only.
//!
//! All behaviour lives in the library modules; see `lib.rs` and
//! `docs/architecture.md`. This file only wires stdin/stdout, constructs
//! the presence manager, runs the message loop, and exits.

use std::io::{self, Write};
use std::process;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use youtube_discord_presence_host::app;
use youtube_discord_presence_host::discord::{error_message, PresenceManager};
use youtube_discord_presence_host::native_messaging::{read_loop, write_message};

/// How often background work runs when no message arrives.
const TICK: Duration = Duration::from_millis(500);

fn main() {
    // Reading blocks, so it gets its own thread; this one keeps sole
    // ownership of the manager and stdout.
    let (sender, messages) = mpsc::channel();
    let reader = thread::spawn(move || {
        read_loop(&mut io::stdin().lock(), |message| {
            sender.send(message).is_ok()
        })
    });
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let mut manager = PresenceManager::new();

    let result = loop {
        let keep_going = match messages.recv_timeout(TICK) {
            Ok(message) => app::dispatch(&message, &mut manager, &mut stdout),
            Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => {
                break reader
                    .join()
                    .unwrap_or_else(|_| Err(io::Error::other("stdin reader panicked")));
            }
        };
        if !keep_going || !app::tick(&mut manager, &mut stdout) {
            // The reader may still be blocked on stdin; exiting ends it.
            break Ok(());
        }
    };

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
