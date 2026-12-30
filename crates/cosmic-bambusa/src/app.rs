//! The input method itself: a Wayland client that grabs the keyboard while a
//! text field is active, feeds the keys to a typing session, and sends the
//! client what the session composes. Keys the session does not want go back to
//! the client through a virtual keyboard.

use std::collections::HashSet;
use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bambusa_session::{Action, Dictionary, Session};
use calloop::timer::{TimeoutAction, Timer};
use calloop::{LoopHandle, LoopSignal, RegistrationToken};
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_keyboard::{KeyState, KeymapFormat};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ContentPurpose;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_keyboard_grab_v2::{
    self, ZwpInputMethodKeyboardGrabV2,
};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_v2::{
    self, ZwpInputMethodV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;

use crate::keyboard::Keyboard;
use crate::output::Output;

const PRESSED: u32 = 1;
const RELEASED: u32 = 0;

/// What the compositor has announced since its last `done`.
#[derive(Default)]
struct Pending {
    /// A text field became active (`true`) or stopped being so (`false`).
    active: Option<bool>,
    purpose: Option<ContentPurpose>,
}

/// How held keys repeat, as the compositor asks.
#[derive(Clone, Copy)]
struct RepeatRate {
    delay: Duration,
    interval: Duration,
}

/// The key being repeated on the session's behalf.
struct Repeat {
    key: u32,
    token: RegistrationToken,
}

pub struct App {
    conn: Connection,
    qh: QueueHandle<Self>,
    loop_handle: LoopHandle<'static, Self>,
    stop: LoopSignal,
    input_method: ZwpInputMethodV2,
    virtual_keyboard: ZwpVirtualKeyboardV1,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,

    session: Session,
    /// The typing method (Telex, VNI, ...), which the shared settings do not
    /// hold.
    method: String,
    output: Output,

    keyboard: Option<Keyboard>,
    /// The keymap the virtual keyboard was last given, and the file it came in.
    keymap: Option<(String, File)>,
    repeat_rate: Option<RepeatRate>,
    repeat: Option<Repeat>,
    /// Keys whose press went on to the client, so their release must too.
    forwarded: HashSet<u32>,

    pending: Pending,
    /// How many `done` events have arrived; the compositor checks it on commit.
    serial: u32,
    active: bool,
    /// The active field takes no composing (a password, a number, ...).
    plain: bool,
    /// Set when the compositor already has an input method.
    pub unavailable: bool,
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        conn: Connection,
        qh: QueueHandle<Self>,
        loop_handle: LoopHandle<'static, Self>,
        stop: LoopSignal,
        input_method: ZwpInputMethodV2,
        virtual_keyboard: ZwpVirtualKeyboardV1,
        method: String,
        dictionary: Arc<Dictionary>,
    ) -> Self {
        let mut config = bambusa_config::load();
        config.input_method.clone_from(&method);
        Self {
            conn,
            qh,
            loop_handle,
            stop,
            input_method,
            virtual_keyboard,
            grab: None,
            session: Session::new(config, dictionary),
            method,
            output: Output::default(),
            keyboard: None,
            keymap: None,
            repeat_rate: None,
            repeat: None,
            forwarded: HashSet::new(),
            pending: Pending::default(),
            serial: 0,
            active: false,
            plain: false,
            unavailable: false,
        }
    }

    /// Apply what the compositor announced since the last `done`.
    fn done(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        let pending = std::mem::take(&mut self.pending);
        match pending.active {
            Some(true) => self.activate(),
            Some(false) => self.deactivate(),
            None => {}
        }
        if !self.active {
            return;
        }
        if let Some(purpose) = pending.purpose {
            let plain = takes_no_composing(purpose);
            if plain && !self.plain {
                let actions = self.session.reset();
                self.send(actions);
            }
            self.plain = plain;
        }
    }

    /// A text field became active: start from a clean state, with the current
    /// settings, and take the keyboard.
    fn activate(&mut self) {
        let mut config = bambusa_config::load();
        config.input_method.clone_from(&self.method);
        // The compositor starts the field with no preedit, so there is nothing
        // to clear.
        let _ = self.session.set_config(config);
        self.output.clear();
        self.stop_repeat();
        self.active = true;
        self.plain = false;
        if self.grab.is_none() {
            self.grab = Some(self.input_method.grab_keyboard(&self.qh, ()));
        }
    }

    /// The text field went away: drop the word and give the keyboard back.
    fn deactivate(&mut self) {
        // Nothing can be sent to a field that is no longer active.
        let _ = self.session.reset();
        self.output.clear();
        self.stop_repeat();
        self.forwarded.clear();
        self.active = false;
        if let Some(grab) = self.grab.take() {
            grab.release();
        }
    }

    fn key(&mut self, time: u32, key: u32, pressed: bool) {
        if !pressed {
            if self.repeat.as_ref().is_some_and(|r| r.key == key) {
                self.stop_repeat();
            }
            if self.forwarded.remove(&key) {
                self.forward(time, key, RELEASED);
            }
            return;
        }
        self.stop_repeat();
        if self.type_key(key) {
            self.start_repeat(key, time);
        } else {
            self.forwarded.insert(key);
            self.forward(time, key, PRESSED);
        }
    }

    /// Give a key press to the session; returns whether it took the key.
    fn type_key(&mut self, key: u32) -> bool {
        let Some(keyboard) = &self.keyboard else {
            return false;
        };
        if !self.active || self.plain {
            return false;
        }
        let (handled, actions) = self.session.process_key(keyboard.press(key));
        self.send(actions);
        handled
    }

    /// Carry out a session's actions in the client.
    fn send(&mut self, actions: Vec<Action>) {
        let Some(batch) = self.output.apply(actions) else {
            return;
        };
        if batch.delete_before > 0 {
            self.input_method
                .delete_surrounding_text(batch.delete_before, 0);
        }
        if !batch.commit.is_empty() {
            self.input_method.commit_string(batch.commit);
        }
        if !batch.preedit.is_empty() {
            let end = batch.preedit.len() as i32;
            self.input_method
                .set_preedit_string(batch.preedit, end, end);
        }
        self.input_method.commit(self.serial);
    }

    /// Pass a key on to the client.
    fn forward(&self, time: u32, key: u32, state: u32) {
        // A virtual keyboard may not send keys before it has a keymap.
        if self.keymap.is_some() {
            self.virtual_keyboard.key(time, key, state);
        }
    }

    /// Repeat a held key the session took; the client repeats the others.
    fn start_repeat(&mut self, key: u32, time: u32) {
        let Some(rate) = self.repeat_rate else {
            return;
        };
        if !self.keyboard.as_ref().is_some_and(|k| k.repeats(key)) {
            return;
        }
        let held_since = Instant::now();
        let timer = Timer::from_duration(rate.delay);
        let token = self.loop_handle.insert_source(timer, move |_, _, app| {
            let now = time.wrapping_add(held_since.elapsed().as_millis() as u32);
            let again = app.repeat_key(key, now);
            // Timers fire outside Wayland dispatch, so nothing else flushes.
            let _ = app.conn.flush();
            if again {
                TimeoutAction::ToDuration(rate.interval)
            } else {
                TimeoutAction::Drop
            }
        });
        if let Ok(token) = token {
            self.repeat = Some(Repeat { key, token });
        }
    }

    /// One repeat of a held key; returns whether to keep repeating it. Once
    /// the session stops taking the key (Backspace with nothing left to
    /// delete), the client takes over.
    fn repeat_key(&mut self, key: u32, time: u32) -> bool {
        if self.type_key(key) {
            return true;
        }
        self.repeat = None;
        self.forwarded.insert(key);
        self.forward(time, key, PRESSED);
        false
    }

    fn stop_repeat(&mut self) {
        if let Some(repeat) = self.repeat.take() {
            self.loop_handle.remove(repeat.token);
        }
    }

    /// Take the layout the compositor uses, and give the same one to the
    /// virtual keyboard so forwarded key codes mean the same thing.
    fn set_keymap(&mut self, file: File, size: u32) {
        let mut bytes = vec![0; size as usize];
        if let Err(err) = file.read_exact_at(&mut bytes, 0) {
            eprintln!("cosmic-bambusa: could not read the keymap: {err}");
            return;
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_end_matches('\0');
        let Some(keyboard) = Keyboard::from_keymap(text) else {
            eprintln!("cosmic-bambusa: the compositor sent a keymap that does not compile");
            return;
        };
        self.keyboard = Some(keyboard);
        // Compositors may send the keymap again in answer to ours; only a
        // different one is worth passing on.
        if self.keymap.as_ref().is_none_or(|(known, _)| known != text) {
            self.virtual_keyboard
                .keymap(KeymapFormat::XkbV1 as u32, file.as_fd(), size);
            self.keymap = Some((text.to_string(), file));
        }
    }

    fn set_modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        if let Some(keyboard) = &mut self.keyboard {
            keyboard.set_modifiers(depressed, latched, locked, group);
        }
        if self.keymap.is_some() {
            self.virtual_keyboard
                .modifiers(depressed, latched, locked, group);
        }
    }
}

/// Fields where composing Vietnamese would only get in the way.
fn takes_no_composing(purpose: ContentPurpose) -> bool {
    matches!(
        purpose,
        ContentPurpose::Password
            | ContentPurpose::Pin
            | ContentPurpose::Digits
            | ContentPurpose::Number
            | ContentPurpose::Phone
    )
}

impl Dispatch<ZwpInputMethodV2, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_v2::Event;
        match event {
            Event::Activate => {
                app.pending = Pending {
                    active: Some(true),
                    purpose: None,
                }
            }
            Event::Deactivate => app.pending.active = Some(false),
            Event::ContentType {
                purpose: WEnum::Value(purpose),
                ..
            } => app.pending.purpose = Some(purpose),
            Event::Done => app.done(),
            Event::Unavailable => {
                app.unavailable = true;
                app.stop.stop();
            }
            // The session keeps track of its own word, so the surrounding
            // text is not needed.
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_keyboard_grab_v2::Event;
        match event {
            Event::Keymap {
                format: WEnum::Value(KeymapFormat::XkbV1),
                fd,
                size,
            } => app.set_keymap(File::from(fd), size),
            Event::Key {
                time,
                key,
                state: WEnum::Value(state),
                ..
            } => app.key(time, key, state == KeyState::Pressed),
            Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => app.set_modifiers(mods_depressed, mods_latched, mods_locked, group),
            Event::RepeatInfo { rate, delay } => {
                app.repeat_rate = (rate > 0).then(|| RepeatRate {
                    delay: Duration::from_millis(delay.max(0) as u64),
                    interval: Duration::from_millis(1000 / rate as u64),
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(App: ignore WlSeat);
delegate_noop!(App: ZwpInputMethodManagerV2);
delegate_noop!(App: ZwpVirtualKeyboardManagerV1);
delegate_noop!(App: ZwpVirtualKeyboardV1);
