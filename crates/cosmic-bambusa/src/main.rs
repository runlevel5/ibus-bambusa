//! cosmic-bambusa: the Vietnamese input method as a Wayland client, for COSMIC
//! and other compositors that offer `input-method-v2` and `virtual-keyboard-v1`.

mod app;
mod keyboard;
mod output;

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use bambusa_session::Dictionary;
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use wayland_client::Connection;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;

use app::App;

const DEFAULT_METHOD: &str = "Telex";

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

fn usage() -> String {
    format!(
        "Usage: cosmic-bambusa [--input-method NAME]\n\nInput methods: {}",
        bambusa_core::input_method_names().join(", ")
    )
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// Run the input method with this typing method.
    Run(String),
    /// Print this and exit.
    Print(String),
}

/// Read the command line; `Err` holds the complaint about a bad one.
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut method = DEFAULT_METHOD.to_string();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" => return Ok(Command::Print(env!("CARGO_PKG_VERSION").to_string())),
            "--help" | "-h" => return Ok(Command::Print(usage())),
            "--input-method" => {
                let name = args.next().ok_or_else(usage)?;
                if bambusa_core::parse_input_method(&name).is_none() {
                    return Err(format!("Unknown input method \"{name}\".\n\n{}", usage()));
                }
                method = name;
            }
            _ => return Err(usage()),
        }
    }
    Ok(Command::Run(method))
}

fn run(method: String) -> Result<(), Box<dyn Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();

    let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
    let input_methods: ZwpInputMethodManagerV2 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "the compositor does not offer input-method-v2")?;
    let virtual_keyboards: ZwpVirtualKeyboardManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "the compositor does not offer virtual-keyboard-v1")?;

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let mut app = App::new(
        conn.clone(),
        qh.clone(),
        event_loop.handle(),
        event_loop.get_signal(),
        input_methods.get_input_method(&seat, &qh, ()),
        virtual_keyboards.create_virtual_keyboard(&seat, &qh, ()),
        method,
        Arc::new(Dictionary::from_path(dict_path())),
    );
    WaylandSource::new(conn, queue).insert(event_loop.handle())?;
    event_loop.run(None, &mut app, |_| {})?;

    if app.unavailable {
        return Err("another input method is already running".into());
    }
    Ok(())
}

fn main() -> ExitCode {
    let method = match parse_args(std::env::args().skip(1)) {
        Ok(Command::Run(method)) => method,
        Ok(Command::Print(text)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(complaint) => {
            eprintln!("{complaint}");
            return ExitCode::FAILURE;
        }
    };
    match run(method) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("cosmic-bambusa: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn picks_the_input_method() {
        assert_eq!(parse(&[]), Ok(Command::Run("Telex".to_string())));
        assert_eq!(
            parse(&["--input-method", "VNI"]),
            Ok(Command::Run("VNI".to_string()))
        );
        assert!(parse(&["--input-method", "Morse"]).is_err());
        assert!(parse(&["--input-method"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
        assert!(matches!(parse(&["--version"]), Ok(Command::Print(_))));
    }
}
