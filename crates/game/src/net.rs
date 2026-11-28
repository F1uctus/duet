use async_channel::{Receiver, Sender};
use duet_protocol::*;

#[cfg(not(target_arch = "wasm32"))]
#[path = "net_native.rs"]
mod implementation;
#[cfg(target_arch = "wasm32")]
#[path = "net_web.rs"]
mod implementation;

pub use implementation::*;

pub struct Handle {
    pub input: Sender<Input>,
    pub events: Receiver<Event>,
}

pub enum Input {
    Command(Command),
    VoiceStart(Seat),
    VoiceStop,
    Mute(bool),
    Leave,
}

pub enum Event {
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Invite(String),
    Snapshot(Box<Snapshot>),
    Offline,
    Closed(String),
    Latency(u64),
    CommandFloor(u64),
    Voice(VoiceState, Option<String>),
}

pub struct Context {
    pub input: Receiver<Input>,
    pub events: Sender<Event>,
}

pub fn channels() -> (Handle, Context) {
    let (input, read) = async_channel::bounded(64);
    let (write, events) = async_channel::bounded(96);
    (
        Handle { input, events },
        Context {
            input: read,
            events: write,
        },
    )
}

pub(crate) fn event(out: &Sender<Event>, value: Event) {
    let _ = out.try_send(value);
}
