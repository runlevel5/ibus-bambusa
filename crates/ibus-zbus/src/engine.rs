//! The `org.freedesktop.IBus.Engine` D-Bus interface and its backing actor.
//!
//! Incoming IBus method calls are async and may interleave; the engine logic
//! and signal emission must stay strictly ordered. So the interface object only
//! forwards each call as a [`Cmd`] over an mpsc channel to a single task that
//! owns the handler and the signal emitter, processing one command to
//! completion before the next. The interface is served with `spawn = false`:
//! by default zbus runs every method call in its own task, which would let two
//! key events race each other to the channel.

use tokio::sync::{mpsc, oneshot};
use zbus::Connection;
use zbus::object_server::SignalEmitter;
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant};

use crate::consts::PREEDIT_COMMIT;
use crate::handler::{Action, EngineHandler};
use crate::types::IBusText;

/// A forwarded IBus method call.
enum Cmd {
    ProcessKey {
        keyval: u32,
        keycode: u32,
        state: u32,
        reply: oneshot::Sender<bool>,
    },
    /// A call that carries no arguments: just the handler method to run.
    Simple(fn(&mut dyn EngineHandler) -> Vec<Action>),
    SetSurroundingText {
        text: String,
        cursor: u32,
        anchor: u32,
    },
    PropertyActivate {
        name: String,
        state: u32,
    },
    CandidateClicked {
        index: u32,
        button: u32,
        state: u32,
    },
    Destroy,
}

/// Owns the handler and emitter; processes commands in order.
struct Actor {
    handler: Box<dyn EngineHandler>,
    emitter: SignalEmitter<'static>,
    /// This engine's connection and object path, used to unregister itself when
    /// the engine is destroyed (so the `ObjectServer` entry does not leak).
    conn: Connection,
    path: OwnedObjectPath,
    /// Held only for its `Drop`: releases the factory's live-engine slot when the
    /// actor task ends (clean destroy, channel close, or panic).
    _live: Box<dyn Send>,
    /// Whether a failed signal has already been reported. A broken connection
    /// fails every signal, so only the first is logged.
    emit_failed: bool,
}

impl Actor {
    async fn run(mut self, mut rx: mpsc::Receiver<Cmd>) {
        while let Some(cmd) = rx.recv().await {
            match cmd {
                Cmd::ProcessKey {
                    keyval,
                    keycode,
                    state,
                    reply,
                } => {
                    let (handled, actions) = self.handler.process_key_event(keyval, keycode, state);
                    self.emit_all(actions).await;
                    let _ = reply.send(handled);
                }
                Cmd::Simple(call) => {
                    let actions = call(self.handler.as_mut());
                    self.emit_all(actions).await;
                }
                Cmd::SetSurroundingText {
                    text,
                    cursor,
                    anchor,
                } => {
                    let actions = self.handler.set_surrounding_text(text, cursor, anchor);
                    self.emit_all(actions).await;
                }
                Cmd::PropertyActivate { name, state } => {
                    let actions = self.handler.property_activate(name, state);
                    self.emit_all(actions).await;
                }
                Cmd::CandidateClicked {
                    index,
                    button,
                    state,
                } => {
                    let actions = self.handler.candidate_clicked(index, button, state);
                    self.emit_all(actions).await;
                }
                Cmd::Destroy => break,
            }
        }
        // The engine was destroyed (or every command sender was dropped):
        // unregister this object so its ObjectServer entry doesn't leak for the
        // process lifetime. This runs in the actor task, not inside the `destroy`
        // method handler, so it can't deadlock on the interface lock. `_live`
        // drops with `self`, releasing the factory's live-engine slot.
        if let Err(err) = self
            .conn
            .object_server()
            .remove::<EngineInterface, _>(self.path.clone())
            .await
        {
            eprintln!(
                "ibus-zbus: could not unregister {}: {err}",
                self.path.as_str()
            );
        }
    }

    async fn emit_all(&mut self, actions: Vec<Action>) {
        for action in actions {
            let signal = action.signal_name();
            // A failed emission (e.g. client gone) shouldn't kill the engine.
            if let Err(err) = self.emit(action).await
                && !self.emit_failed
            {
                self.emit_failed = true;
                eprintln!("ibus-zbus: could not emit {signal}: {err}");
            }
        }
    }

    async fn emit(&mut self, action: Action) -> zbus::Result<()> {
        let e = &self.emitter;
        match action {
            Action::CommitText(text) => {
                EngineInterface::commit_text(e, IBusText::new(text).into()).await
            }
            Action::UpdatePreedit {
                text,
                cursor_pos,
                visible,
                underline,
            } => {
                let t = if underline {
                    IBusText::with_underline(text)
                } else {
                    IBusText::new(text)
                };
                EngineInterface::update_preedit_text(
                    e,
                    t.into(),
                    cursor_pos,
                    visible,
                    PREEDIT_COMMIT,
                )
                .await
            }
            Action::HidePreedit => EngineInterface::hide_preedit_text(e).await,
            Action::ForwardKeyEvent {
                keyval,
                keycode,
                state,
            } => EngineInterface::forward_key_event(e, keyval, keycode, state).await,
            Action::DeleteSurroundingText { offset, nchars } => {
                EngineInterface::delete_surrounding_text(e, offset, nchars).await
            }
            Action::UpdateAuxiliaryText { text, visible } => {
                EngineInterface::update_auxiliary_text(e, IBusText::new(text).into(), visible).await
            }
            Action::HideAuxiliaryText => EngineInterface::hide_auxiliary_text(e).await,
            Action::UpdateLookupTable { table, visible } => {
                EngineInterface::update_lookup_table(e, (*table).into(), visible).await
            }
            Action::HideLookupTable => EngineInterface::hide_lookup_table(e).await,
            Action::RegisterProperties(props) => {
                EngineInterface::register_properties(e, (*props).into()).await
            }
            Action::UpdateProperty(prop) => {
                EngineInterface::update_property(e, (*prop).into()).await
            }
            Action::RequireSurroundingText => EngineInterface::require_surrounding_text(e).await,
        }
    }
}

/// The exported `org.freedesktop.IBus.Engine` object: a thin forwarder.
pub(crate) struct EngineInterface {
    cmds: mpsc::Sender<Cmd>,
}

impl EngineInterface {
    /// Build the interface object plus the future that drives `handler` and
    /// emits via `emitter`. Spawn the future on the runtime; serve the returned
    /// interface at the object path `emitter` was created for.
    pub(crate) fn new(
        handler: Box<dyn EngineHandler>,
        emitter: SignalEmitter<'static>,
        conn: Connection,
        path: OwnedObjectPath,
        live: Box<dyn Send>,
    ) -> (Self, impl std::future::Future<Output = ()>) {
        let (tx, rx) = mpsc::channel(64);
        let actor = Actor {
            handler,
            emitter,
            conn,
            path,
            _live: live,
            emit_failed: false,
        };
        (Self { cmds: tx }, actor.run(rx))
    }

    /// Queue `cmd` for the actor. The actor is gone once the engine has been
    /// destroyed; a call that arrives after that is dropped.
    async fn send(&self, cmd: Cmd) {
        let _ = self.cmds.send(cmd).await;
    }

    async fn call(&self, method: fn(&mut dyn EngineHandler) -> Vec<Action>) {
        self.send(Cmd::Simple(method)).await;
    }
}

/// The string inside a serialised `IBusText`, or `None` if `value` is not one.
fn variant_text(value: Variant<'_>) -> Option<String> {
    let owned = OwnedVariant::try_from(value).ok()?;
    Some(IBusText::try_from(owned).ok()?.text)
}

#[zbus::interface(name = "org.freedesktop.IBus.Engine", spawn = false)]
impl EngineInterface {
    async fn process_key_event(&self, keyval: u32, keycode: u32, state: u32) -> bool {
        let (reply, rx) = oneshot::channel();
        if self
            .cmds
            .send(Cmd::ProcessKey {
                keyval,
                keycode,
                state,
                reply,
            })
            .await
            .is_err()
        {
            return false;
        }
        rx.await.unwrap_or(false)
    }

    async fn focus_in(&self) {
        self.call(|h| h.focus_in()).await;
    }

    async fn focus_out(&self) {
        self.call(|h| h.focus_out()).await;
    }

    async fn reset(&self) {
        self.call(|h| h.reset()).await;
    }

    async fn enable(&self) {
        self.call(|h| h.enable()).await;
    }

    async fn disable(&self) {
        self.call(|h| h.disable()).await;
    }

    async fn set_surrounding_text(&self, text: Variant<'_>, cursor_index: u32, anchor_pos: u32) {
        let Some(text) = variant_text(text) else {
            eprintln!("ibus-zbus: SetSurroundingText: the text is not an IBusText");
            return;
        };
        self.send(Cmd::SetSurroundingText {
            text,
            cursor: cursor_index,
            anchor: anchor_pos,
        })
        .await;
    }

    async fn set_cursor_location(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    async fn set_capabilities(&self, _caps: u32) {}

    async fn set_content_type(&self, _purpose: u32, _hints: u32) {}

    async fn property_activate(&self, name: String, state: u32) {
        self.send(Cmd::PropertyActivate { name, state }).await;
    }

    async fn candidate_clicked(&self, index: u32, button: u32, state: u32) {
        self.send(Cmd::CandidateClicked {
            index,
            button,
            state,
        })
        .await;
    }

    async fn page_up(&self) {
        self.call(|h| h.page_up()).await;
    }

    async fn page_down(&self) {
        self.call(|h| h.page_down()).await;
    }

    async fn cursor_up(&self) {
        self.call(|h| h.cursor_up()).await;
    }

    async fn cursor_down(&self) {
        self.call(|h| h.cursor_down()).await;
    }

    async fn destroy(&self) {
        self.send(Cmd::Destroy).await;
    }

    #[zbus(signal)]
    async fn commit_text(emitter: &SignalEmitter<'_>, text: Variant<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_preedit_text(
        emitter: &SignalEmitter<'_>,
        text: Variant<'_>,
        cursor_pos: u32,
        visible: bool,
        mode: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn show_preedit_text(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn hide_preedit_text(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_auxiliary_text(
        emitter: &SignalEmitter<'_>,
        text: Variant<'_>,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn hide_auxiliary_text(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_lookup_table(
        emitter: &SignalEmitter<'_>,
        table: Variant<'_>,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn hide_lookup_table(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn register_properties(
        emitter: &SignalEmitter<'_>,
        props: Variant<'_>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_property(emitter: &SignalEmitter<'_>, prop: Variant<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn forward_key_event(
        emitter: &SignalEmitter<'_>,
        keyval: u32,
        keycode: u32,
        state: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn delete_surrounding_text(
        emitter: &SignalEmitter<'_>,
        offset: i32,
        nchars: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn require_surrounding_text(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use zbus::object_server::Interface;

    use super::*;

    #[test]
    fn method_calls_are_dispatched_in_order() {
        let (cmds, _rx) = mpsc::channel(1);
        // A task per call would let key events overtake each other.
        assert!(!EngineInterface { cmds }.spawn_tasks_for_methods());
    }
}
