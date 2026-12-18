mod control;
mod media;
mod model;
mod net;
mod session;
#[cfg(test)]
mod session_tests;

use control::Shared;
use media::{MAX_VIDEO, lock};
use model::Command;
use std::ffi::{CStr, c_char};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::Ordering::*,
    mpsc::{SyncSender, sync_channel},
};
use std::thread::{self, JoinHandle};

struct Engine {
    shared: Arc<Shared>,
    commands: SyncSender<Command>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

impl Command {
    fn barrier(&self) -> bool {
        matches!(
            self,
            Self::Join { .. }
                | Self::Logout
                | Self::Leave
                | Self::Mute { value: true }
                | Self::Deafen { value: true }
        )
    }
}

impl Engine {
    fn new() -> Self {
        let shared = Arc::new(Shared::default());
        let clone = shared.clone();
        let (commands, rx) = sync_channel(64);
        let thread = thread::Builder::new()
            .name("pico-control".into())
            .spawn(move || control::run(clone, rx));
        if thread.is_err() {
            lock(&shared.view).error = "制御スレッドを起動できません";
        }
        Self {
            shared,
            commands,
            worker: Mutex::new(thread.ok()),
        }
    }

    fn enqueue(&self, cmd: Command) -> bool {
        let io = &self.shared.io;
        if io.shutdown.load(Acquire) {
            return false;
        }
        let barrier = cmd.barrier();
        if barrier {
            io.pending.fetch_add(1, AcqRel);
            io.silence();
        }
        match cmd {
            Command::Leave | Command::Join { .. } | Command::Logout => io.stop(),
            Command::StopShare => io.stop_share(),
            Command::StopWatch => io.stop_watch(),
            Command::Deafen { value: true } => io.audible.store(false, Release),
            _ => (),
        }
        if self.commands.try_send(cmd).is_err() {
            if barrier {
                io.pending.fetch_sub(1, AcqRel);
            }
            return false;
        }
        true
    }
}

/// Initialize once per process, before any callbacks.
#[unsafe(no_mangle)]
pub extern "C" fn pico_init() {
    ENGINE.get_or_init(Engine::new);
}

#[unsafe(no_mangle)]
pub extern "C" fn pico_shutdown() {
    if let Some(engine) = ENGINE.get() {
        engine.shared.io.shutdown.store(true, Release);
        engine.shared.io.stop();
        let _ = engine.commands.try_send(Command::Leave);
        if let Some(task) = lock(&engine.worker).take() {
            let _ = task.join();
        }
    }
}

/// # Safety
/// json must reference a readable NUL-terminated UTF-8 string for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_command(json: *const c_char) -> i32 {
    if json.is_null() {
        return 0;
    }
    // SAFETY: caller owns a terminated string.
    let data = unsafe { CStr::from_ptr(json) }.to_bytes();
    if data.len() > 4096 {
        return 0;
    }
    let (Some(c), Some(e)) = (Command::parse(data), ENGINE.get()) else {
        return 0;
    };
    i32::from(e.enqueue(c))
}

unsafe fn copy_json(data: &[u8], out: *mut u8, capacity: usize) -> usize {
    if out.is_null() || capacity <= data.len() {
        return 0;
    }
    // SAFETY: callers supply a distinct, writable output buffer of capacity bytes.
    unsafe {
        out.copy_from_nonoverlapping(data.as_ptr(), data.len());
        out.add(data.len()).write(0);
    }
    data.len()
}

/// # Safety
/// out must reference capacity writable bytes, not shared with other calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_snapshot(out: *mut u8, capacity: usize) -> usize {
    let Some(e) = ENGINE.get() else { return 0 };
    let mut view = lock(&e.shared.view).clone();
    {
        let levels = lock(&e.shared.io.levels);
        view.stats = levels.stats.clone();
        for m in view.rooms.iter_mut().flat_map(|room| &mut room.members) {
            m.speaking = levels.speaking.contains(&m.device_id);
        }
    }
    let Ok(bytes) = serde_json::to_vec(&view) else {
        return 0;
    };
    // SAFETY: forwarded output buffer from caller.
    unsafe { copy_json(&bytes, out, capacity) }
}

/// # Safety
/// out must reference capacity writable bytes owned by the credential store bridge.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_take_refresh(out: *mut u8, capacity: usize) -> usize {
    let Some(e) = ENGINE.get() else { return 0 };
    let mut pending = lock(&e.shared.vault);
    let Some(v) = pending.as_ref() else { return 0 };
    // SAFETY: forwarded output buffer from caller.
    let len = unsafe { copy_json(v.as_bytes(), out, capacity) };
    if len > 0 {
        *pending = None;
    }
    len
}

/// # Safety
/// One producer. pcm must contain n readable, aligned f32 samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_input(pcm: *const f32, n: usize) {
    let Some(e) = ENGINE.get() else { return };
    let io = &e.shared.io;
    if pcm.is_null() || n > 8192 || !io.transmitting.load(Acquire) || io.pending.load(Acquire) != 0
    {
        return;
    }
    let before = io.generation.load(Acquire);
    // SAFETY: valid callback buffer, copied synchronously.
    io.mic.push(unsafe { std::slice::from_raw_parts(pcm, n) });
    if before != io.generation.load(Acquire) {
        io.mic.clear();
    }
}

/// # Safety
/// One consumer. pcm must contain n writable, aligned f32 samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_output(pcm: *mut f32, n: usize) {
    if pcm.is_null() || n > 8192 {
        return;
    }
    // SAFETY: output is exclusively borrowed for this callback.
    let out = unsafe { std::slice::from_raw_parts_mut(pcm, n) };
    if let Some(e) = ENGINE.get()
        && e.shared.io.audible.load(Acquire)
    {
        e.shared.io.speaker.pop(out);
    } else {
        out.fill(0.0);
    }
}

/// # Safety
/// One producer. pcm must contain n readable, aligned f32 samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_game_audio(pcm: *const f32, n: usize) {
    if let Some(e) = ENGINE.get()
        && !pcm.is_null()
        && n <= 8192
        && e.shared.io.capturing.load(Acquire)
    {
        // SAFETY: valid callback buffer, copied synchronously.
        e.shared
            .io
            .game
            .push(unsafe { std::slice::from_raw_parts(pcm, n) });
    }
}

/// # Safety
/// data points to a readable Annex B access unit of size bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_video_in(data: *const u8, size: usize, tick: u32) -> i32 {
    if data.is_null() || size == 0 || size > MAX_VIDEO {
        return 0;
    }
    let Some(e) = ENGINE.get() else { return 0 };
    let mut tx = lock(&e.shared.io.tx);
    let Some(q) = tx.as_mut() else { return 0 };
    // SAFETY: caller's buffer is copied during the call.
    q.push(
        unsafe { std::slice::from_raw_parts(data, size) }.to_vec(),
        tick,
    );
    i32::from(std::mem::take(&mut q.request))
}

/// # Safety
/// out and tick must be non-overlapping, writable buffers of capacity bytes and one u32.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pico_video_out(out: *mut u8, capacity: usize, tick: *mut u32) -> usize {
    if out.is_null() || tick.is_null() {
        return 0;
    }
    let Some(e) = ENGINE.get() else { return 0 };
    let Some((unit, time)) = lock(&e.shared.io.rx).as_mut().and_then(|q| q.pop()) else {
        return 0;
    };
    if unit.len() > capacity {
        return 0;
    }
    // SAFETY: input length checked and output pointers provided by caller.
    unsafe {
        out.copy_from_nonoverlapping(unit.as_ptr(), unit.len());
        tick.write(time);
    }
    unit.len()
}

#[cfg(test)]
mod ffi_tests;
