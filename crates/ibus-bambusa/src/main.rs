//! The ibus-bambusa engine binary: connects to IBus and serves a factory whose
//! engines compose Vietnamese in preedit mode.

mod dict;
mod engines;
mod keysyms;
mod macros;
mod preedit;

use bambusa_config::Config;
use gettextrs::{LocaleCategory, bind_textdomain_codeset, bindtextdomain, setlocale, textdomain};
use ibus_zbus::{EngineHandler, Factory, address, consts};
use preedit::PreeditHandler;

const BUS_NAME: &str = "org.freedesktop.IBus.bambusa";
const GETTEXT_DOMAIN: &str = "ibus-bambusa";
const LOCALEDIR: &str = "/usr/share/locale";

/// Set up the process locale and the gettext domain.
///
/// Must run before any other thread exists: `setlocale` mutates process-global
/// state, so it has to be called ahead of the tokio runtime starting.
fn init_i18n() {
    // SAFETY: called from `main` before the runtime is built, while the process
    // is still single-threaded, so nothing can read the locale concurrently.
    unsafe {
        setlocale(LocaleCategory::LcAll, "");
    }
    let _ = bindtextdomain(GETTEXT_DOMAIN, LOCALEDIR);
    let _ = bind_textdomain_codeset(GETTEXT_DOMAIN, "UTF-8");
    let _ = textdomain(GETTEXT_DOMAIN);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|arg| arg == "--version") {
        println!(env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    init_i18n();
    run()
}

#[tokio::main]
async fn run() -> Result<(), Box<dyn std::error::Error>> {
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
