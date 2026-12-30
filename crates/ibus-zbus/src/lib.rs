//! Engine-side IBus binding for ibus-bambusa, built on zbus.
//!
//! An engine implements [`EngineHandler`]: IBus calls become method calls on
//! it, and the [`Action`]s it returns are emitted back as IBus signals, in
//! order. Serve a [`Factory`] on a connection from [`address::builder`] and
//! IBus gets one handler per input context.

pub mod address;
pub mod consts;
mod engine;
mod factory;
mod handler;
mod types;

pub use factory::Factory;
pub use handler::{Action, EngineHandler};
pub use types::{
    IBusAttrList, IBusAttribute, IBusComponent, IBusEngineDesc, IBusLookupTable, IBusPropList,
    IBusProperty, IBusText,
};
