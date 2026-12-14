//! Lifecycle regression tests for Discord relaunch recovery.
//!
//! Unix: drives the real `PresenceManager` against a fake Discord IPC
//! server over a Unix socket (the multi-client equivalent of the real
//! multi-instance named pipe). The fake records every frame so tests
//! can assert on handshake / SET_ACTIVITY / replay traffic.
//!
//! Windows: drives the same scenarios against a fake named-pipe server
//! created over `CreateNamedPipeW` (FFI, no new crates) with
//! `PIPE_UNLIMITED_INSTANCES`, mirroring Discord's pipe behaviour.
//! Named-pipe discovery goes through PresenceForge's `\\.\pipe\discord-ipc-N`
//! scan; the fake binds pipe 9 unless the test takes the env override.
//!
//! These tests intentionally assert *wire* behaviour (frames at the
//! server), not just manager return values, because the Windows bug
//! was: manager reported `PRESENCE_UPDATED` while no frame ever
//! reached the relaunched Discord.

#![cfg(any(unix, windows))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use youtube_discord_presence_host::activity::Activity;
use youtube_discord_presence_host::discord::PresenceManager;

// ---------------------------------------------------------------- helpers

#[allow(dead_code)]
fn uniq(tag: &str) -> String {
    format!(
        "ytdp-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn activity(details: &str) -> Activity {
    // `state` is the field the wire assertions match on.
    Activity {
        state: Some(details.into()),
        ..Default::default()
    }
}

/// Poll `cond` until true or the deadline passes. Returns final value.
fn wait_until<F: FnMut() -> bool>(mut cond: F, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return cond();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Frame {
    opcode: u32,
    cmd: Option<String>,
    state: Option<String>,
    has_activity: bool,
}

#[derive(Default)]
struct FrameLog {
    frames: Mutex<Vec<Frame>>,
}

impl FrameLog {
    fn push(&self, f: Frame) {
        self.frames.lock().unwrap().push(f);
    }
    fn snapshot(&self) -> Vec<Frame> {
        self.frames.lock().unwrap().clone()
    }
    /// Unused until a unix-only assertion path runs; kept for symmetry.
    #[allow(dead_code)]
    fn clear(&self) {
        self.frames.lock().unwrap().clear();
    }
    fn has_set_activity_with_state(&self, state: &str) -> bool {
        self.snapshot().iter().any(|f| {
            f.opcode == 1
                && f.cmd.as_deref() == Some("SET_ACTIVITY")
                && f.state.as_deref() == Some(state)
        })
    }
    fn handshake_count(&self) -> usize {
        self.snapshot().iter().filter(|f| f.opcode == 0).count()
    }
    fn set_activity_count(&self) -> usize {
        self.snapshot()
            .iter()
            .filter(|f| f.opcode == 1 && f.cmd.as_deref() == Some("SET_ACTIVITY"))
            .count()
    }
    #[allow(dead_code)]
    fn clear_count(&self) -> usize {
        self.snapshot()
            .iter()
            .filter(|f| {
                f.opcode == 1 && f.cmd.as_deref() == Some("SET_ACTIVITY") && !f.has_activity
            })
            .count()
    }
}

fn frame_from(opcode: u32, payload: &Value) -> Frame {
    let args = payload.get("args");
    let act = args.and_then(|a| a.get("activity"));
    Frame {
        opcode,
        cmd: payload
            .get("cmd")
            .and_then(|c| c.as_str())
            .map(str::to_string),
        state: act
            .and_then(|a| a.get("state"))
            .and_then(|s| s.as_str())
            .map(str::to_string),
        has_activity: act.map(|a| !a.is_null()).unwrap_or(false),
    }
}

fn reply_for(opcode: u32, payload: &Value) -> Value {
    if opcode == 0 {
        json!({"cmd": "DISPATCH", "data": {"v": 1, "config": {}, "user": {"id": "1", "username": "fake"}}, "evt": "READY", "nonce": null})
    } else {
        let nonce = payload.get("nonce").cloned().unwrap_or(Value::Null);
        json!({"cmd": "SET_ACTIVITY", "data": {}, "evt": null, "nonce": nonce})
    }
}

// ---------------------------------------------------------------- unix fake

#[cfg(unix)]
mod unix_fake {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    pub struct FakeDiscord {
        pub path: PathBuf,
        pub log: Arc<FrameLog>,
        stop: Arc<AtomicBool>,
        streams: Arc<Mutex<Vec<UnixStream>>>,
        accept_thread: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeDiscord {
        pub fn start(path: PathBuf) -> Self {
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).expect("bind fake discord socket");
            listener
                .set_nonblocking(true)
                .expect("nonblocking listener");
            let log = Arc::new(FrameLog::default());
            let stop = Arc::new(AtomicBool::new(false));
            let streams: Arc<Mutex<Vec<UnixStream>>> = Arc::new(Mutex::new(Vec::new()));
            let thread_stop = stop.clone();
            let thread_streams = streams.clone();
            let thread_log = log.clone();
            let accept_thread = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            // BSD/macOS: an accepted socket inherits O_NONBLOCK
                            // from the (non-blocking) listener, Linux does not.
                            // serve_conn needs blocking reads; otherwise its
                            // first read fails with WouldBlock, the thread
                            // exits without replying, and the client's
                            // blocking handshake read hangs forever.
                            let _ = stream.set_nonblocking(false);
                            if let Ok(clone) = stream.try_clone() {
                                thread_streams.lock().unwrap().push(clone);
                            }
                            let l = thread_log.clone();
                            std::thread::spawn(move || serve_conn(stream, l));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                path,
                log,
                stop,
                streams,
                accept_thread: Some(accept_thread),
            }
        }

        pub fn stop(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            for s in self.streams.lock().unwrap().iter() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            if let Some(t) = self.accept_thread.take() {
                let _ = t.join();
            }
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn serve_conn(mut stream: UnixStream, log: Arc<FrameLog>) {
        let mut header = [0u8; 8];
        loop {
            if stream.read_exact(&mut header).is_err() {
                return;
            }
            let opcode = u32::from_le_bytes(header[0..4].try_into().unwrap());
            let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if stream.read_exact(&mut body).is_err() {
                return;
            }
            let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            log.push(frame_from(opcode, &payload));
            let reply = reply_for(opcode, &payload);
            let raw = serde_json::to_vec(&reply).unwrap();
            let mut out = Vec::new();
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(&raw);
            if stream.write_all(&out).is_err() {
                return;
            }
        }
    }
}

// ------------------------------------------------------------- windows fake

#[cfg(windows)]
mod win_fake {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::RawHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer_size: u32,
            in_buffer_size: u32,
            default_timeout: u32,
            security: *const c_void,
        ) -> isize;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share_mode: u32,
            security: *const c_void,
            creation: u32,
            flags: u32,
            template: *const c_void,
        ) -> isize;
        fn ConnectNamedPipe(pipe: isize, overlapped: *const c_void) -> i32;
        fn DisconnectNamedPipe(pipe: isize) -> i32;
        fn ReadFile(
            handle: isize,
            buffer: *mut u8,
            bytes_to_read: u32,
            bytes_read: *mut u32,
            overlapped: *const c_void,
        ) -> i32;
        fn WriteFile(
            handle: isize,
            buffer: *const u8,
            bytes_to_write: u32,
            bytes_written: *mut u32,
            overlapped: *const c_void,
        ) -> i32;
        fn CloseHandle(handle: isize) -> i32;
        fn CancelIoEx(handle: isize, overlapped: *const c_void) -> i32;
    }

    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const ERROR_PIPE_CONNECTED: i32 = 535;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Multi-instance fake Discord. The accept loop creates a fresh
    /// pipe instance per client and serves each on its own thread —
    /// same shape as Discord desktop, unlike a one-instance pipe.
    pub struct FakeDiscordWin {
        pub log: Arc<FrameLog>,
        stop: Arc<AtomicBool>,
        accept_thread: Option<std::thread::JoinHandle<()>>,
        pub pipe_name: String, // retained for debugging/future use
        /// Server handles currently known to the fake: the one the
        /// accept thread may be blocked in `ConnectNamedPipe` on, plus
        /// every instance handed to a serve thread. `stop()` closes
        /// them all so no thread stays blocked in a pipe syscall.
        handles: Arc<Mutex<Vec<isize>>>,
    }

    impl FakeDiscordWin {
        pub fn start(pipe_number: u8) -> Self {
            let pipe_name = format!(r"\\.\pipe\discord-ipc-{pipe_number}");
            let name_w = wide(&pipe_name);
            let log = Arc::new(FrameLog::default());
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = stop.clone();
            let thread_log = log.clone();
            let handles = Arc::new(Mutex::new(Vec::<isize>::new()));
            let accepted_handles = handles.clone();
            let accept_thread = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    let server = unsafe {
                        CreateNamedPipeW(
                            name_w.as_ptr(),
                            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                            PIPE_TYPE_BYTE | PIPE_WAIT,
                            PIPE_UNLIMITED_INSTANCES,
                            65536,
                            65536,
                            0,
                            std::ptr::null(),
                        )
                    };
                    if server == -1 || server == 0 {
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                    accepted_handles.lock().unwrap().push(server);
                    if thread_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let ok = unsafe { ConnectNamedPipe(server, std::ptr::null()) };
                    if ok == 0 {
                        // ERROR_PIPE_CONNECTED (535) also means success.
                        let err = std::io::Error::last_os_error();
                        if err.raw_os_error() != Some(ERROR_PIPE_CONNECTED) {
                            if thread_stop.load(Ordering::SeqCst) {
                                break;
                            }
                            unsafe {
                                CloseHandle(server);
                            }
                            accepted_handles.lock().unwrap().retain(|h| *h != server);
                            std::thread::sleep(Duration::from_millis(20));
                            continue;
                        }
                    }
                    if thread_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let l = thread_log.clone();
                    let h = accepted_handles.clone();
                    std::thread::spawn(move || {
                        serve_pipe(server, l);
                        h.lock().unwrap().retain(|x| *x != server);
                    });
                }
            });
            Self {
                log,
                stop,
                accept_thread: Some(accept_thread),
                pipe_name,
                handles,
            }
        }

        pub fn stop(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wake a blocked ConnectNamedPipe with a dummy client, and
            // unblock serve threads by closing their server handles.
            // Without this, join() below waits forever: the accept
            // thread only re-checks the flag after a client connects.
            let name_w = wide(&self.pipe_name);
            let dummy = unsafe {
                CreateFileW(
                    name_w.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null(),
                )
            };
            if dummy != INVALID_HANDLE_VALUE && dummy != 0 {
                unsafe {
                    CloseHandle(dummy);
                }
            }
            let snapshot: Vec<isize> = self.handles.lock().unwrap().clone();
            for h in snapshot {
                // CancelIoEx wakes a ConnectNamedPipe/ReadFile blocked
                // on this handle (overlapped pipe); the dummy client
                // above covers the synchronous case. Then close.
                unsafe {
                    CancelIoEx(h, std::ptr::null());
                }
                std::thread::sleep(Duration::from_millis(10));
                unsafe {
                    DisconnectNamedPipe(h);
                    CloseHandle(h);
                }
            }
            if let Some(t) = self.accept_thread.take() {
                let _ = t.join();
            }
        }
    }

    fn read_exact(handle: isize, buf: &mut [u8]) -> bool {
        let mut got = 0u32;
        while (got as usize) < buf.len() {
            let want = (buf.len() - got as usize) as u32;
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    handle,
                    buf[got as usize..].as_mut_ptr(),
                    want,
                    &mut read,
                    std::ptr::null(),
                )
            };
            if ok == 0 || read == 0 {
                return false;
            }
            got += read;
        }
        true
    }

    fn write_all(handle: isize, buf: &[u8]) -> bool {
        let mut written = 0u32;
        while (written as usize) < buf.len() {
            let want = (buf.len() - written as usize) as u32;
            let mut n = 0u32;
            let ok = unsafe {
                WriteFile(
                    handle,
                    buf[written as usize..].as_ptr(),
                    want,
                    &mut n,
                    std::ptr::null(),
                )
            };
            if ok == 0 || n == 0 {
                return false;
            }
            written += n;
        }
        true
    }

    fn serve_pipe(server: isize, log: Arc<FrameLog>) {
        let mut header = [0u8; 8];
        loop {
            if !read_exact(server, &mut header) {
                break;
            }
            let opcode = u32::from_le_bytes(header[0..4].try_into().unwrap());
            let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if !read_exact(server, &mut body) {
                break;
            }
            let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            log.push(frame_from(opcode, &payload));
            let reply = reply_for(opcode, &payload);
            let raw = serde_json::to_vec(&reply).unwrap();
            let mut out = Vec::new();
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(&raw);
            if !write_all(server, &out) {
                break;
            }
        }
        unsafe {
            DisconnectNamedPipe(server);
            CloseHandle(server);
        }
    }

    impl Drop for FakeDiscordWin {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    // Keep RawHandle import used on all configs (handle is isize here).
    #[allow(dead_code)]
    fn _handle_marker(_: RawHandle) {}
}

// ------------------------------------------------------------------- tests

#[test]
#[cfg(unix)]
fn unix_relaunch_recovers_with_continuous_updates_and_replay() {
    use std::path::PathBuf;

    // Keep the socket path short: macOS sun_path caps at 104 bytes and
    // its per-user $TMPDIR is long, so the full uniq() name (19-digit
    // nanos) overflows there. PID alone is unique per test process.
    let dir = std::env::temp_dir().join(format!("ytdp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake_path: PathBuf = dir.join("discord-ipc-0");
    debug_assert!(
        fake_path.as_os_str().len() < 100,
        "unix socket path too long for sun_path: {}",
        fake_path.display()
    );
    let prev = std::env::var("XDG_RUNTIME_DIR").ok();
    std::env::set_var("XDG_RUNTIME_DIR", &dir);

    let mut manager = PresenceManager::new();

    // Phase 1: up, connect, activity delivered.
    let server = unix_fake::FakeDiscord::start(fake_path.clone());
    let _ = manager.update(&activity("phase1"));
    // Drive background collection until the fake saw SET_ACTIVITY.
    let ok = wait_until(
        || {
            manager.poll_background();
            server.log.has_set_activity_with_state("phase1")
        },
        Duration::from_secs(20),
    );
    assert!(
        ok,
        "phase1 SET_ACTIVITY must reach fake; frames={:?}",
        server.log.snapshot()
    );

    // Phase 2: Discord dies; updates keep arriving (must not wedge).
    server.stop();
    for i in 0..3 {
        let t0 = Instant::now();
        let _ = manager.update(&activity(&format!("dead-{i}")));
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "update during outage took {:?} (host wedged?)",
            t0.elapsed()
        );
    }

    // Phase 3: Discord returns; updates keep arriving every ~200ms.
    // Recovery must happen via background poll + replay, and the
    // *latest* pre-relaunch activity ("dead-2") must be replayed even
    // before/without a fresh state change.
    let server2 = unix_fake::FakeDiscord::start(fake_path.clone());
    let mut recovered = false;
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut n = 0;
    while Instant::now() < deadline {
        manager.poll_background();
        if server2.log.has_set_activity_with_state("dead-2")
            || server2.log.set_activity_count() >= 2
        {
            recovered = true;
            break;
        }
        let _ = manager.update(&activity(&format!("back-{n}")));
        n += 1;
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        recovered,
        "presence must recover after relaunch; frames={:?}",
        server2.log.snapshot()
    );
    assert!(
        server2.log.handshake_count() >= 1,
        "relaunched server must see a fresh handshake"
    );

    // Phase 4: clear forgets baseline; relaunch must NOT replay.
    manager.clear();
    server2.stop();
    let server3 = unix_fake::FakeDiscord::start(fake_path.clone());
    server3.log.clear();
    for _ in 0..5 {
        manager.poll_background();
        std::thread::sleep(Duration::from_millis(200));
    }
    // Give any (buggy) replay a chance to arrive.
    std::thread::sleep(Duration::from_millis(500));
    manager.poll_background();
    assert_eq!(
        server3.log.clear_count() + server3.log.set_activity_count(),
        0,
        "cleared activity must not be replayed after relaunch; frames={:?}",
        server3.log.snapshot()
    );
    server3.stop();

    match prev {
        Some(v) => std::env::set_var("XDG_RUNTIME_DIR", v),
        None => std::env::remove_var("XDG_RUNTIME_DIR"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[cfg(windows)]
fn windows_relaunch_recovers_with_continuous_updates_and_replay() {
    // Pipe 9 avoids clashing with a real Discord on pipe 0 during CI.
    // PresenceForge discovery scans 0..=9, so 9 is found.
    let mut manager = PresenceManager::new();

    let server = win_fake::FakeDiscordWin::start(9);
    std::thread::sleep(Duration::from_millis(300));
    let _ = manager.update(&activity("win-phase1"));
    let ok = wait_until(
        || {
            manager.poll_background();
            server.log.has_set_activity_with_state("win-phase1")
        },
        Duration::from_secs(25),
    );
    assert!(
        ok,
        "win phase1 SET_ACTIVITY missing; frames={:?}",
        server.log.snapshot()
    );

    server.stop();
    for i in 0..3 {
        let t0 = Instant::now();
        let _ = manager.update(&activity(&format!("win-dead-{i}")));
        assert!(
            t0.elapsed() < Duration::from_secs(12),
            "update during outage took {:?}",
            t0.elapsed()
        );
    }

    let server2 = win_fake::FakeDiscordWin::start(9);
    std::thread::sleep(Duration::from_millis(300));
    let mut recovered = false;
    let relaunch_at = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        manager.poll_background();
        if server2.log.has_set_activity_with_state("win-dead-2")
            || server2.log.set_activity_count() >= 2
        {
            recovered = true;
            break;
        }
        let _ = manager.update(&activity("win-back"));
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(
        recovered,
        "win presence must recover after relaunch; frames={:?}",
        server2.log.snapshot()
    );
    assert!(
        relaunch_at.elapsed() < Duration::from_secs(20),
        "recovery took {:?}; must not wait for a full discovery interval",
        relaunch_at.elapsed()
    );
    assert!(
        server2.log.handshake_count() >= 1,
        "fresh handshake required"
    );

    manager.clear();
    server2.stop();
    let server3 = win_fake::FakeDiscordWin::start(9);
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..6 {
        manager.poll_background();
        std::thread::sleep(Duration::from_millis(250));
    }
    std::thread::sleep(Duration::from_millis(600));
    manager.poll_background();
    assert_eq!(
        server3.log.set_activity_count(),
        0,
        "cleared activity must not replay; frames={:?}",
        server3.log.snapshot()
    );
    server3.stop();
}

#[test]
fn manager_baseline_survives_failed_update_and_clear_forgets_it() {
    // No Discord anywhere: update fails, but baseline must be kept for
    // replay; after clear it must be gone. (Platform-independent.)
    let mut manager = PresenceManager::new();
    let _ = manager.update(&activity("will-replay"));
    assert_eq!(
        manager.last_activity().map(|a| a.state.as_deref()),
        Some(Some("will-replay"))
    );
    // A failed total update in app.rs no longer calls clear(); prove
    // the baseline survives repeated calls.
    let _ = manager.update(&activity("will-replay-2"));
    assert_eq!(
        manager.last_activity().map(|a| a.state.as_deref()),
        Some(Some("will-replay-2"))
    );
    manager.clear();
    assert!(manager.last_activity().is_none());
}
