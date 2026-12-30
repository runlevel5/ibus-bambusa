//! The ibus-bambusa engine binary: connects to IBus and serves a factory whose
//! engines compose Vietnamese in preedit mode.

mod engines;
mod i18n;
mod keysyms;
mod preedit;

use std::path::PathBuf;
use std::sync::Arc;

use bambusa_session::Dictionary;
use ibus_zbus::{EngineHandler, Factory, address, consts};
use preedit::PreeditHandler;

const BUS_NAME: &str = "org.freedesktop.IBus.bambusa";

/// The data directory the build installs into (Meson passes its `datadir`).
const DATADIR: &str = match option_env!("BAMBUSA_DATADIR") {
    Some(dir) => dir,
    None => "/usr/share",
};

/// The installed word list for dictionary-based spell-check.
fn dict_path() -> PathBuf {
    [DATADIR, "ibus-bambusa", "vietnamese.cm.dict"]
        .iter()
        .collect()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|arg| arg == "--version") {
        println!(env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let config = bambusa_config::load();
    // One lazily-loaded word list, shared by every engine instance.
    let dictionary = Arc::new(Dictionary::from_path(dict_path()));

    let factory = Factory::new(move |engine_name| {
        let mut cfg = config.clone();
        cfg.input_method = engines::method_for_engine(engine_name).to_string();
        Box::new(PreeditHandler::new(cfg, dictionary.clone())) as Box<dyn EngineHandler>
    });
    // Serve the factory and claim the bus name as part of connecting, so the
    // factory is already in place when IBus sees the name appear.
    let _connection = address::builder()?
        .serve_at(consts::FACTORY_PATH, factory)
        .name(BUS_NAME)
        .build()
        .await?;

    eprintln!("ibus-bambusa: registered {BUS_NAME}, serving factory");
    std::future::pending::<()>().await;
    Ok(())
}
