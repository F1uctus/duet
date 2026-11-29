use axum::{
    Json, Router,
    body::Body,
    extract::{
        DefaultBodyLimit, Path, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use duet_protocol::*;
use duet_rules::{GameRules, WordGame, dictionary};
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;

type Subscriber = mpsc::Sender<ServerMessage>;
const INVITE_MS: u64 = 600_000;
const ROOM_IDLE_MS: u64 = 3_600_000;
const MAX_MESSAGE: usize = 64 * 1024;

fn token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>())
}

#[derive(Clone, Default)]
pub struct IceConfig {
    pub stun: Vec<String>,
    pub turn: Vec<String>,
    pub turn_secret: Option<String>,
}

impl IceConfig {
    fn credentials(&self, id: &str) -> Vec<IceServer> {
        let mut servers = vec![];
        if !self.stun.is_empty() {
            servers.push(IceServer {
                urls: self.stun.clone(),
                username: String::new(),
                credential: String::new(),
            });
        }
        if let Some(secret) = &self.turn_secret
            && !self.turn.is_empty()
        {
            let expiry = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                + 7200;
            let username = format!("{expiry}:{id}");
            let mut mac =
                Hmac::<Sha1>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
            mac.update(username.as_bytes());
            servers.push(IceServer {
                urls: self.turn.clone(),
                username,
                credential: STANDARD.encode(mac.finalize().into_bytes()),
            });
        }
        servers
    }
}

struct Player {
    resume: String,
    conn: u64,
    sender: Option<Subscriber>,
}

struct RoomData {
    game: WordGame,
    invites: [Option<String>; 2],
    players: [Option<Player>; 2],
    created: u64,
    touched: u64,
    revision: u64,
    generation: u64,
}

struct Room {
    data: Mutex<RoomData>,
}

impl RoomData {
    fn send(&self, seat: Seat, message: ServerMessage) {
        if let Some(sender) = self.players[seat.index()]
            .as_ref()
            .and_then(|p| p.sender.as_ref())
        {
            let _ = sender.try_send(message);
        }
    }

    fn send_state(&self, seat: Seat, now: u64) {
        self.send(
            seat,
            ServerMessage::State {
                snapshot: Box::new(self.game.view(seat, now)),
            },
        );
    }

    fn publish(&mut self, now: u64) {
        let revision = self.game.revision();
        if revision != self.revision {
            self.revision = revision;
            for seat in Seat::ALL {
                self.send_state(seat, now);
            }
        }
    }
}

struct Inner {
    mode: Mode,
    origin: Instant,
    epoch_ms: u64,
    rooms: Mutex<HashMap<String, Arc<Room>>>,
    ice: IceConfig,
}

#[derive(Clone)]
pub struct Hub(Arc<Inner>);

impl Hub {
    pub fn new(mode: Mode, ice: IceConfig) -> Self {
        Self(Arc::new(Inner {
            mode,
            origin: Instant::now(),
            epoch_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            rooms: Mutex::default(),
            ice,
        }))
    }

    fn now(&self) -> u64 {
        self.0.epoch_ms + self.0.origin.elapsed().as_millis() as u64
    }

    pub fn create(&self, settings: impl Into<GameSettings>) -> Option<RoomInvite> {
        self.create_with_dictionary(settings, None)
    }

    pub fn create_with_dictionary(
        &self,
        settings: impl Into<GameSettings>,
        words: Option<Vec<String>>,
    ) -> Option<RoomInvite> {
        let settings = settings.into();
        let mut rooms = self.0.rooms.lock().unwrap();
        if rooms.len() >= 128 {
            return None;
        }
        let now = self.now();
        let invite = RoomInvite {
            room: token(),
            host: token(),
            guest: token(),
            dictionary_size: words.as_ref().map(Vec::len),
        };
        rooms.insert(
            invite.room.clone(),
            Arc::new(Room {
                data: Mutex::new(RoomData {
                    game: WordGame::new(self.0.mode, settings, rand::random())
                        .with_dictionary(words)
                        .with_identity(invite.room.clone()),
                    invites: [Some(invite.host.clone()), Some(invite.guest.clone())],
                    players: [None, None],
                    created: now,
                    touched: now,
                    revision: 0,
                    generation: 0,
                }),
            }),
        );
        Some(invite)
    }

    pub fn maintenance(&self) -> tokio::task::JoinHandle<()> {
        let hub = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(80));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let now = hub.now();
                hub.0.rooms.lock().unwrap().retain(|_, room| {
                    let mut data = room.data.lock().unwrap();
                    if data.game.tick(now) {
                        data.publish(now);
                    }
                    now.saturating_sub(data.touched) < ROOM_IDLE_MS
                });
            }
        })
    }

    pub fn attach(
        &self,
        id: &str,
        first: ClientMessage,
        sender: Subscriber,
    ) -> anyhow::Result<Session> {
        let room = self
            .0
            .rooms
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Комната закрыта"))?;
        let now = self.now();
        let mut data = room.data.lock().unwrap();
        let (seat, profile) = match first {
            ClientMessage::Join {
                version: VERSION,
                key,
                profile,
            } => {
                let seat = Seat::ALL
                    .into_iter()
                    .find(|s| data.invites[s.index()].as_ref() == Some(&key))
                    .filter(|_| now.saturating_sub(data.created) < INVITE_MS)
                    .ok_or_else(|| anyhow::anyhow!("Приглашение истекло или уже использовано"))?;
                (seat, Some(profile))
            }
            ClientMessage::Resume {
                version: VERSION,
                key,
            } => {
                let seat = Seat::ALL
                    .into_iter()
                    .find(|s| {
                        data.players[s.index()]
                            .as_ref()
                            .is_some_and(|p| p.resume == key)
                    })
                    .ok_or_else(|| anyhow::anyhow!("Сессия истекла"))?;
                (seat, None)
            }
            _ => anyhow::bail!("Неподдерживаемая версия или неверное приглашение"),
        };
        if data.game.phase() == Phase::Interrupted {
            anyhow::bail!("Матч прерван");
        }
        let index = seat.index();
        let resume = data.players[index]
            .as_ref()
            .map_or_else(token, |player| player.resume.clone());
        let ice = self.0.ice.credentials(&resume[..8]);
        sender.try_send(ServerMessage::Welcome {
            resume: resume.clone(),
            ice,
            command_floor: data.game.command_floor(seat),
        })?;
        data.generation += 1;
        let conn = data.generation;
        data.players[index] = Some(Player {
            resume,
            conn,
            sender: Some(sender),
        });
        if let Some(profile) = profile {
            data.invites[index] = None;
            data.game.set_player(seat, profile, now);
        } else {
            data.game.connected(seat, true, now);
        }
        data.touched = now;
        if data.revision == data.game.revision() {
            data.send_state(seat, now);
        } else {
            data.publish(now);
        }
        drop(data);
        Ok(Session {
            hub: self.clone(),
            room,
            seat,
            conn,
        })
    }
}

pub struct Session {
    hub: Hub,
    room: Arc<Room>,
    seat: Seat,
    conn: u64,
}

impl Session {
    fn current(&self, data: &RoomData) -> bool {
        data.players[self.seat.index()]
            .as_ref()
            .is_some_and(|player| player.conn == self.conn)
    }

    pub fn handle(&self, message: ClientMessage) -> bool {
        let now = self.hub.now();
        let mut data = self.room.data.lock().unwrap();
        if !self.current(&data) {
            return false;
        }
        data.touched = now;
        match message {
            ClientMessage::Command { command } => {
                let applied = data.game.command(self.seat, command, now);
                data.send(
                    self.seat,
                    ServerMessage::Ack {
                        id: command.id,
                        applied,
                    },
                );
                data.publish(now);
            }
            ClientMessage::Ping { id } => data.send(self.seat, ServerMessage::Pong { id }),
            ClientMessage::Signal { signal } if self.hub.0.mode == Mode::Remote => {
                data.send(self.seat.other(), ServerMessage::Signal { signal });
            }
            ClientMessage::Leave => {
                data.game.leave(self.seat, now);
                data.publish(now);
                return false;
            }
            _ => {}
        }
        true
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let now = self.hub.now();
        let mut data = self.room.data.lock().unwrap();
        if self.current(&data) {
            if let Some(player) = &mut data.players[self.seat.index()] {
                player.sender = None;
            }
            data.game.connected(self.seat, false, now);
            data.publish(now);
        }
    }
}

pub struct Asset {
    pub name: &'static str,
    pub content: &'static [u8],
}

#[derive(Clone)]
pub struct WebAssets {
    pub directory: PathBuf,
    pub bundled: &'static [Asset],
}

#[derive(Clone)]
struct HttpState {
    hub: Hub,
    web: WebAssets,
    origin: Arc<str>,
}

pub fn router(hub: Hub, web: WebAssets, origin: String) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/rooms", post(create_room))
        .route("/room/{id}/ws", get(upgrade))
        .fallback(get(static_file))
        .layer(DefaultBodyLimit::max(dictionary::MAX_WORD_FILE_BYTES))
        .with_state(HttpState {
            hub,
            web,
            origin: origin.into(),
        })
}

fn allowed(headers: &HeaderMap, origin: &str) -> bool {
    // Native clients omit Origin. Browser clients have to use the served origin.
    headers
        .get(header::ORIGIN)
        .is_none_or(|value| value == origin)
}

async fn create_room(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(body): Json<RoomRequest>,
) -> Response {
    if state.hub.0.mode != Mode::Remote || !allowed(&headers, &state.origin) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if body.version != VERSION
        || !body.settings.is_valid()
        || body.words.as_ref().is_some_and(|words| {
            words.len() < body.settings.word_count() || !dictionary::valid_dictionary(words)
        })
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match state.hub.create_with_dictionary(body.settings, body.words) {
        Some(invite) => ([(header::CACHE_CONTROL, "no-store")], Json(invite)).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn upgrade(
    State(state): State<HttpState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if !allowed(&headers, &state.origin) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| websocket(socket, state.hub, id))
        .into_response()
}

async fn websocket(socket: WebSocket, hub: Hub, id: String) {
    let (mut write, mut read) = socket.split();
    let Ok(Some(Ok(Message::Text(first)))) =
        tokio::time::timeout(Duration::from_secs(8), read.next()).await
    else {
        return;
    };
    let Ok(first) = serde_json::from_str(&first) else {
        return;
    };
    let (tx, mut rx) = mpsc::channel(96);
    let session = match hub.attach(&id, first, tx) {
        Ok(session) => session,
        Err(error) => {
            let message = ServerMessage::Error {
                message: error.to_string(),
            };
            let _ = write
                .send(Message::text(serde_json::to_string(&message).unwrap()))
                .await;
            return;
        }
    };
    loop {
        tokio::select! {
            incoming = tokio::time::timeout(Duration::from_secs(8), read.next()) => {
                match incoming {
                    Ok(Some(Ok(Message::Text(text)))) => {
                        if let Ok(message) = serde_json::from_str(&text) && !session.handle(message) { break; }
                    }
                    Ok(Some(Ok(Message::Pong(_) | Message::Ping(_)))) => {}
                    _ => break,
                }
            }
            message = rx.recv() => {
                let Some(message) = message else { break };
                let text = serde_json::to_string(&message).unwrap();
                if !matches!(tokio::time::timeout(Duration::from_secs(2), write.send(Message::text(text))).await, Ok(Ok(()))) {
                    break;
                }
            }
        }
    }
}

async fn static_file(State(state): State<HttpState>, headers: HeaderMap, uri: Uri) -> Response {
    let path = uri.path().strip_prefix('/').unwrap_or_default();
    let path = if path.is_empty() { "index.html" } else { path };
    if path.split('/').any(|part| {
        part.is_empty()
            || part.starts_with('.')
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (content_type, cache) = match path.rsplit('.').next().unwrap_or_default() {
        "html" => ("text/html; charset=utf-8", "no-store"),
        "js" => ("text/javascript; charset=utf-8", "no-cache"),
        "wasm" => ("application/wasm", "no-cache"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let gzip = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|item| item.trim() == "gzip"));
    let compressed = format!("{path}.gz");
    let candidates = if gzip {
        [Some(compressed.as_str()), Some(path)]
    } else {
        [Some(path), None]
    };
    for name in candidates.into_iter().flatten() {
        let body = if let Some(asset) = state.web.bundled.iter().find(|asset| asset.name == name) {
            Body::from(asset.content)
        } else if let Ok(bytes) = tokio::fs::read(state.web.directory.join(name)).await {
            Body::from(bytes)
        } else {
            continue;
        };
        let mut response = (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, cache),
                (header::VARY, "Accept-Encoding"),
                (header::REFERRER_POLICY, "no-referrer"),
            ],
            body,
        )
            .into_response();
        if name == compressed {
            response
                .headers_mut()
                .insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
        }
        return response;
    }
    (
        StatusCode::NOT_FOUND,
        "Build the browser bundle with scripts/build-web.sh",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join(hub: &Hub, id: &str, key: &str) -> (Session, mpsc::Receiver<ServerMessage>) {
        let (sender, messages) = mpsc::channel(32);
        let session = hub
            .attach(
                id,
                ClientMessage::Join {
                    version: VERSION,
                    key: key.into(),
                    profile: Profile::new("Игрок", 0),
                },
                sender,
            )
            .unwrap();
        (session, messages)
    }

    fn next_state(messages: &mut mpsc::Receiver<ServerMessage>) -> Snapshot {
        let mut latest = None;
        while let Ok(message) = messages.try_recv() {
            if let ServerMessage::State { snapshot } = message {
                latest = Some(*snapshot);
            }
        }
        latest.unwrap()
    }

    #[test]
    fn invitations_are_single_use_and_resume_protects_against_old_disconnects() {
        let hub = Hub::new(Mode::Lan, IceConfig::default());
        let invite = hub.create(Difficulty::Normal).unwrap();
        let (old, mut messages) = join(&hub, &invite.room, &invite.guest);
        let ServerMessage::Welcome { resume, .. } = messages.try_recv().unwrap() else {
            panic!("expected welcome")
        };
        let (sender, mut messages) = mpsc::channel(32);
        assert!(
            hub.attach(
                &invite.room,
                ClientMessage::Join {
                    version: VERSION,
                    key: invite.guest.clone(),
                    profile: Profile::new("другой игрок", 0),
                },
                sender.clone()
            )
            .is_err()
        );
        let current = hub
            .attach(
                &invite.room,
                ClientMessage::Resume {
                    version: VERSION,
                    key: resume,
                },
                sender,
            )
            .unwrap();
        drop(old);
        assert!(current.handle(ClientMessage::Ping { id: 7 }));
        assert!(next_state(&mut messages).online[Seat::Guest.index()]);
    }

    #[test]
    fn room_never_forwards_the_active_word_to_the_other_seat() {
        let hub = Hub::new(Mode::Lan, IceConfig::default());
        let invite = hub.create(Difficulty::Normal).unwrap();
        let (host, mut host_messages) = join(&hub, &invite.room, &invite.host);
        let (guest, mut guest_messages) = join(&hub, &invite.room, &invite.guest);
        let start = Command {
            id: 1,
            match_id: 0,
            turn: 0,
            round: 0,
            action: Action::StartMatch,
        };
        assert!(host.handle(ClientMessage::Command { command: start }));
        let waiting = next_state(&mut host_messages);
        let turn = Command {
            id: 2,
            match_id: waiting.match_id,
            turn: 0,
            round: waiting.round,
            action: Action::StartTurn,
        };
        let active = if waiting.active == Seat::Host {
            &host
        } else {
            &guest
        };
        assert!(active.handle(ClientMessage::Command { command: turn }));
        let views = [
            next_state(&mut host_messages),
            next_state(&mut guest_messages),
        ];
        for view in views {
            assert_eq!(view.phase, Phase::Playing);
            assert_eq!(view.word.is_some(), view.seat == waiting.active);
        }
    }
}
