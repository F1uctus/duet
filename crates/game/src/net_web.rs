use super::*;
use futures_util::{FutureExt, select_biased};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{CloseEvent, MessageEvent, Request, RequestInit, Response, WebSocket};
use web_time::Instant;

#[path = "voice_web.rs"]
mod voice;

pub fn connect(url: String, profile: Profile) -> Handle {
    let (handle, context) = channels();
    wasm_bindgen_futures::spawn_local(async move {
        let Some(invite) = InviteLink::parse(&url) else {
            event(
                &context.events,
                Event::Closed("Проверьте ссылку на комнату".into()),
            );
            return;
        };
        let local = web_sys::window().and_then(|window| window.location().origin().ok());
        if local.as_deref() != Some(invite.base.origin().ascii_serialization().as_str()) {
            if let Some(window) = web_sys::window() {
                let _ = window.location().set_href(&url);
            }
            return;
        }
        if let Err(message) = drive(invite, profile, &context).await {
            event(&context.events, Event::Closed(message));
        }
    });
    handle
}

pub fn create_remote(
    settings: GameSettings,
    words: Option<Vec<String>>,
    profile: Profile,
) -> Handle {
    let (handle, context) = channels();
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(message) = host_room(settings, words, profile, &context).await {
            event(&context.events, Event::Closed(message));
        }
    });
    handle
}

async fn host_room(
    settings: GameSettings,
    words: Option<Vec<String>>,
    profile: Profile,
    context: &Context,
) -> Result<(), String> {
    let unavailable = "Сервер комнаты недоступен";
    let window = web_sys::window().ok_or(unavailable)?;
    let origin = window.location().origin().map_err(|_| unavailable)?;
    let base = url::Url::parse(&origin).map_err(|_| unavailable)?;
    let dictionary_size = words.as_ref().map(Vec::len);
    let request_body = serde_json::to_string(&RoomRequest {
        version: VERSION,
        settings,
        words,
    })
    .map_err(|_| "Не удалось подготовить настройки комнаты")?;
    let abort = web_sys::AbortController::new().map_err(|_| unavailable)?;
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(&request_body.into());
    init.set_signal(Some(&abort.signal()));
    let request = Request::new_with_str_and_init("/api/rooms", &init).map_err(|_| unavailable)?;
    request
        .headers()
        .set("Content-Type", "application/json")
        .map_err(|_| unavailable)?;
    let fetch = JsFuture::from(window.fetch_with_request(&request)).fuse();
    let timeout = TimeoutFuture::new(8000).fuse();
    let leave = context.input.recv().fuse();
    futures_util::pin_mut!(fetch, timeout, leave);
    let response = select_biased! {
        _ = leave => { abort.abort(); return Ok(()); },
        result = fetch => result.map_err(|_| unavailable)?.dyn_into::<Response>().map_err(|_| unavailable)?,
        _ = timeout => { abort.abort(); return Err(unavailable.into()); },
    };
    if !response.ok() {
        return Err(match response.status() {
            403 => "Создайте комнату на сайте удалённой игры",
            503 => "Сервер занят. Попробуйте ещё раз чуть позже",
            _ => "Не удалось создать комнату",
        }
        .into());
    }
    let body = JsFuture::from(response.text().map_err(|_| unavailable)?)
        .await
        .map_err(|_| unavailable)?
        .as_string()
        .ok_or(unavailable)?;
    let data: RoomInvite = serde_json::from_str(&body).map_err(|_| unavailable)?;
    if data.dictionary_size != dictionary_size {
        return Err("Сервер не поддерживает пользовательский словарь".into());
    }
    let link = InviteLink::make(&base, &data.room, &data.host, None);
    let invite = InviteLink::parse(&link).ok_or("Сервер вернул неверное приглашение")?;
    if context.input.is_closed() {
        return Ok(());
    }
    event(
        &context.events,
        Event::Invite(InviteLink::make(&base, &data.room, &data.guest, None)),
    );
    drive(invite, profile, context).await
}

enum Packet {
    Open,
    Message(ServerMessage),
    Closed,
}

struct Socket {
    socket: WebSocket,
    inbox: Receiver<Packet>,
    _open: Closure<dyn FnMut(web_sys::Event)>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _closed: Closure<dyn FnMut(CloseEvent)>,
}

impl Socket {
    fn new(url: &str) -> Result<Self, String> {
        let socket = WebSocket::new(url).map_err(|_| "Не удалось открыть соединение")?;
        let (tx, inbox) = async_channel::bounded(96);
        let send = tx.clone();
        let open = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            let _ = send.try_send(Packet::Open);
        });
        let send = tx.clone();
        let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(value) = event.data().as_string()
                && let Ok(message) = serde_json::from_str(&value)
            {
                let _ = send.try_send(Packet::Message(message));
            }
        });
        let closed = Closure::<dyn FnMut(CloseEvent)>::new(move |_| {
            let _ = tx.try_send(Packet::Closed);
        });
        socket.set_onopen(Some(open.as_ref().unchecked_ref()));
        socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(closed.as_ref().unchecked_ref()));
        Ok(Self {
            socket,
            inbox,
            _open: open,
            _message: message,
            _closed: closed,
        })
    }

    async fn wait(&self) -> bool {
        let result = self.inbox.recv().fuse();
        let timeout = TimeoutFuture::new(6000).fuse();
        futures_util::pin_mut!(result, timeout);
        select_biased! { packet = result => matches!(packet, Ok(Packet::Open)), _ = timeout => false }
    }

    fn send(&self, message: ClientMessage) -> bool {
        self.socket
            .send_with_str(&serde_json::to_string(&message).unwrap())
            .is_ok()
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
    }
}

async fn drive(invite: InviteLink, profile: Profile, context: &Context) -> Result<(), String> {
    let store = web_sys::window().and_then(|window| window.session_storage().ok().flatten());
    let storage_key = format!("duet.resume.{}", invite.room);
    let mut resume = store
        .as_ref()
        .and_then(|store| store.get_item(&storage_key).ok().flatten());
    let mut lost: Option<Instant> = None;
    loop {
        let socket = Socket::new(invite.socket_url().as_str())?;
        if socket.wait().await {
            socket.send(match &resume {
                Some(key) => ClientMessage::Resume {
                    version: VERSION,
                    key: key.clone(),
                },
                None => ClientMessage::Join {
                    version: VERSION,
                    key: invite.key.clone(),
                    profile: profile.clone(),
                },
            });
            let mut ice = vec![];
            let mut pending = Vec::new();
            let mut voice: Option<voice::Voice> = None;
            let (ready, started) = async_channel::bounded(1);
            let mut voice_starting = false;
            let mut voice_allowed = false;
            let mut ping = (0, Instant::now());
            let mut heard = Instant::now();
            loop {
                let packet = socket.inbox.recv().fuse();
                let input = context.input.recv().fuse();
                let beat_ms = 2000u64.saturating_sub(ping.1.elapsed().as_millis() as u64) as u32;
                let beat = TimeoutFuture::new(beat_ms).fuse();
                let voice_ready = started.recv().fuse();
                futures_util::pin_mut!(packet, input, beat, voice_ready);
                select_biased! {
                    packet = packet => {
                        heard = Instant::now();
                        match packet {
                            Ok(Packet::Message(ServerMessage::Welcome { resume: key, ice: config, command_floor })) => {
                                if let Some(store) = &store { let _ = store.set_item(&storage_key, &key); }
                                event(&context.events, Event::CommandFloor(command_floor));
                                resume = Some(key); ice = config; lost = None;
                            }
                            Ok(Packet::Message(ServerMessage::State { snapshot })) => event(&context.events, Event::Snapshot(snapshot)),
                            Ok(Packet::Message(ServerMessage::Pong { id })) if id == ping.0 =>
                                event(&context.events, Event::Latency(ping.1.elapsed().as_millis() as u64)),
                            Ok(Packet::Message(ServerMessage::Signal { signal })) => {
                                if let Some(voice) = &voice { voice.signal(signal); }
                                else if pending.len() < 64 { pending.push(signal); }
                            }
                            Ok(Packet::Message(ServerMessage::Error { message })) => {
                                if let Some(store) = &store { let _ = store.remove_item(&storage_key); }
                                return Err(message);
                            }
                            Err(_) | Ok(Packet::Closed) => break,
                            _ => {},
                        }
                    },
                    input = input => match input {
                        Ok(Input::Command(command)) => {
                            if !socket.send(ClientMessage::Command { command }) { break; }
                        }
                        Ok(Input::VoiceStart(seat)) => {
                            if voice_starting { continue; }
                            drop(voice.take());
                            voice_starting = true;
                            voice_allowed = true;
                            let (ice, socket, events, ready) = (ice.clone(), socket.socket.clone(), context.events.clone(), ready.clone());
                            let signals = std::mem::take(&mut pending);
                            wasm_bindgen_futures::spawn_local(async move {
                                let result = voice::Voice::start(seat, ice, socket, events, signals).await;
                                let _ = ready.send(result).await;
                            });
                        }
                        Ok(Input::VoiceStop) => { voice_allowed = false; drop(voice.take()); }
                Ok(Input::Mute(muted)) => {
                            if let Some(voice) = &voice { voice.mute(muted); }
                        }
                        Ok(Input::Leave) | Err(_) => {
                            socket.send(ClientMessage::Leave);
                            if let Some(store) = &store { let _ = store.remove_item(&storage_key); }
                            return Ok(());
                        }
                    },
                    result = voice_ready => {
                        voice_starting = false;
                        match result {
                            Ok(Ok(new)) if voice_allowed => {
                                for signal in pending.drain(..) { new.signal(signal); }
                                voice = Some(new);
                            }
                            Ok(Err(message)) if voice_allowed => event(&context.events, Event::Voice(VoiceState::Lost, Some(message))),
                            _ => {}
                        }
                    },
                    _ = beat => {
                        if heard.elapsed().as_secs() >= 7 { break; }
                        ping = (ping.0 + 1, Instant::now());
                        if !socket.send(ClientMessage::Ping { id: ping.0 }) { break; }
                    },
                }
            }
        }
        if resume.is_none() {
            return Err("Нет связи с комнатой. Проверьте сеть и приглашение.".into());
        }
        event(&context.events, Event::Offline);
        if lost.get_or_insert_with(Instant::now).elapsed().as_millis() >= RECONNECT_MS as u128 {
            return Err("Связь с комнатой потеряна".into());
        }
        let input = context.input.recv().fuse();
        let wait = TimeoutFuture::new(700).fuse();
        futures_util::pin_mut!(input, wait);
        select_biased! {
            incoming = input => { if matches!(incoming, Ok(Input::Leave) | Err(_)) { return Ok(()); } },
            _ = wait => {},
        }
    }
}
