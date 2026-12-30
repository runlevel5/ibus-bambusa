//! A minimal IBus engine that echoes the typed ASCII character.
//!
//! Run inside a session with the IBus daemon available. It registers the
//! `org.freedesktop.IBus.bambusa` bus name and serves a factory whose engines
//! commit each typed character straight back — enough to prove the binding
//! talks to IBus end to end.

use ibus_zbus::{Action, EngineHandler, Factory, address, consts};

/// Commits each typed ASCII character as it is.
struct EchoHandler;

impl EngineHandler for EchoHandler {
    fn process_key_event(
        &mut self,
        keyval: u32,
        _keycode: u32,
        _state: u32,
    ) -> (bool, Vec<Action>) {
        match char::from_u32(keyval).filter(char::is_ascii_graphic) {
            Some(c) => (true, vec![Action::CommitText(c.to_string())]),
            None => (false, Vec::new()),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let factory = Factory::new(|_engine_name| Box::new(EchoHandler) as Box<dyn EngineHandler>);
    let _connection = address::builder()?
        .serve_at(consts::FACTORY_PATH, factory)
        .name("org.freedesktop.IBus.bambusa")
        .build()
        .await?;

    println!("echo engine registered; serving the IBus factory…");
    std::future::pending::<()>().await;
    Ok(())
}
