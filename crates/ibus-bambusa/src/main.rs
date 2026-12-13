//! The ibus-bambusa engine binary: connects to IBus and serves a factory whose
//! engines compose Vietnamese in preedit mode.

mod dict;
mod engines;
mod i18n;
mod keysyms;
mod macros;
mod preedit;

use bambusa_config::Config;
use ibus_zbus::{EngineHandler, Factory, address, consts};
use preedit::PreeditHandler;

const BUS_NAME: &str = "org.freedesktop.IBus.bambusa";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|arg| arg == "--version") {
        println!(env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let config = Config::load();

    let factory = Factory::new(move |engine_name| {
        let mut cfg = config.clone();
        cfg.input_method = engines::method_for_engine(engine_name).to_string();
        Box::new(PreeditHandler::new(cfg)) as Box<dyn EngineHandler>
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
