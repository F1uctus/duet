use super::*;
use anyhow::{Context as _, Result, anyhow};
use axum::serve::ListenerExt;
use duet_rooms::{Hub, IceConfig, WebAssets};
use futures_util::{SinkExt, StreamExt};
use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{RecvStream, SendStream, presets},
};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;
use url::Url;

#[path = "voice_native.rs"]
mod voice;

const ALPN: &[u8] = b"f1uctus/duet/1";
const MAX_FRAME: usize = 65536;

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

struct Link {
    out: Sender<ClientMessage>,
    incoming: Receiver<ServerMessage>,
}

fn launch(
    job: impl std::future::Future<Output = Result<()>> + Send + 'static,
    events: Sender<Event>,
) {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("duet-network")
            .build()
            .expect("network runtime")
    });
    runtime.spawn(async move {
        if let Err(error) = job.await {
            event(&events, Event::Closed(error.to_string()));
        }
    });
}

pub fn connect(url: String, profile: Profile) -> Handle {
    let (handle, context) = channels();
    let events = context.events.clone();
    launch(
        async move {
            let invite =
                InviteLink::parse(&url).ok_or_else(|| anyhow!("Проверьте ссылку на комнату"))?;
            drive(invite, profile, context).await
        },
        events,
    );
    handle
}

pub fn create_remote(
    base: String,
    settings: GameSettings,
    words: Option<Vec<String>>,
    profile: Profile,
) -> Handle {
    let (handle, context) = channels();
    let events = context.events.clone();
    launch(
        async move {
            let base = Url::parse(base.trim()).context("Проверьте адрес сервера")?;
            if !matches!(base.scheme(), "http" | "https")
                || !base.has_host()
                || !base.username().is_empty()
                || base.password().is_some()
            {
                anyhow::bail!("Укажите HTTP или HTTPS адрес сервера");
            }
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .build()?;
            let dictionary_size = words.as_ref().map(Vec::len);
            let data: RoomInvite = client
                .post(base.join("/api/rooms")?)
                .json(&RoomRequest {
                    version: VERSION,
                    settings,
                    words,
                })
                .send()
                .await
                .context("Сервер комнаты недоступен")?
                .error_for_status()?
                .json()
                .await?;
            if data.dictionary_size != dictionary_size {
                anyhow::bail!("Сервер не поддерживает пользовательский словарь");
            }
            event(
                &context.events,
                Event::Invite(InviteLink::make(&base, &data.room, &data.guest, None)),
            );
            drive(
                InviteLink::parse(&InviteLink::make(&base, &data.room, &data.host, None)).unwrap(),
                profile,
                context,
            )
            .await
        },
        events,
    );
    handle
}

pub fn create_lan(settings: GameSettings, words: Option<Vec<String>>, profile: Profile) -> Handle {
    let (handle, context) = channels();
    let events = context.events.clone();
    launch(
        async move {
            let address = lan_address()?;
            let hub = Hub::new(Mode::Lan, IceConfig::default());
            let invite = hub
                .create_with_dictionary(settings, words)
                .context("Не удалось создать комнату")?;
            let http = tokio::net::TcpListener::bind((address, 0))
                .await
                .context("Доступ к локальной сети")?;
            let endpoint = endpoint(address).await?;
            let udp = endpoint
                .bound_sockets()
                .into_iter()
                .find(|a| a.ip() == IpAddr::V4(address))
                .context("Не удалось открыть порт Iroh")?;
            let base = Url::parse(&format!("http://{}", http.local_addr()?))?;
            let iroh = format!("{}@{udp}", endpoint.id());
            let _maintenance = Abort(hub.maintenance());
            let web = WebAssets {
                directory: std::env::var_os("DUET_WEB_DIR")
                    .map(Into::into)
                    .unwrap_or_else(|| "dist/web".into()),
                bundled: WEB_FILES,
            };
            let http_hub = hub.clone();
            let origin = base.origin().ascii_serialization();
            let _http = Abort(tokio::spawn(async move {
                let _ = axum::serve(
                    http.tap_io(|socket| {
                        let _ = socket.set_nodelay(true);
                    }),
                    duet_rooms::router(http_hub, web, origin),
                )
                .await;
            }));
            let iroh_hub = hub.clone();
            let room_id = invite.room.clone();
            let _quic = Abort(tokio::spawn(async move {
                while let Some(incoming) = endpoint.accept().await {
                    let hub = iroh_hub.clone();
                    let room = room_id.clone();
                    tokio::spawn(async move {
                        if let Ok(connection) = incoming.await {
                            let _ = serve_iroh(connection, hub, room).await;
                        }
                    });
                }
            }));
            event(
                &context.events,
                Event::Invite(InviteLink::make(
                    &base,
                    &invite.room,
                    &invite.guest,
                    Some(&iroh),
                )),
            );
            let host =
                InviteLink::parse(&InviteLink::make(&base, &invite.room, &invite.host, None))
                    .unwrap();
            drive(host, profile, context).await
        },
        events,
    );
    handle
}

struct Abort(tokio::task::JoinHandle<()>);
impl Drop for Abort {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn lan_address() -> Result<Ipv4Addr> {
    if let Ok(address) = std::env::var("DUET_LAN_IP") {
        return Ok(address.parse()?);
    }
    let interfaces = if_addrs::get_if_addrs()?;
    let mut usable = interfaces
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() => {
                Some((i.name, ip))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    usable.sort_by_key(|(name, ip)| {
        let network = name == "en0" || name.starts_with("wl") || name.starts_with("ap");
        (
            !network,
            !ip.is_private(),
            name.starts_with("docker") || name.starts_with("tun"),
        )
    });
    usable
        .first()
        .map(|(_, ip)| *ip)
        .context("Подключитесь к общей Wi-Fi сети")
}

async fn endpoint(ip: Ipv4Addr) -> Result<Endpoint> {
    Endpoint::builder(presets::Minimal)
        .alpns(vec![ALPN.to_vec()])
        .bind_addr(SocketAddr::from((ip, 0)))?
        .bind()
        .await
        .map_err(Into::into)
}

async fn write_frame(stream: &mut SendStream, message: &impl serde::Serialize) -> Result<()> {
    let encoded = serde_json::to_vec(message)?;
    anyhow::ensure!(encoded.len() <= MAX_FRAME, "Слишком большое сообщение");
    AsyncWriteExt::write_u32(stream, encoded.len() as u32).await?;
    AsyncWriteExt::write_all(stream, &encoded).await?;
    Ok(())
}

async fn read_frame<T: serde::de::DeserializeOwned>(stream: &mut RecvStream) -> Result<T> {
    let size = stream.read_u32().await? as usize;
    anyhow::ensure!(size <= MAX_FRAME, "Слишком большое сообщение");
    let mut data = vec![0; size];
    AsyncReadExt::read_exact(stream, &mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}

async fn serve_iroh(connection: iroh::endpoint::Connection, hub: Hub, room: String) -> Result<()> {
    let (mut write, mut read) =
        tokio::time::timeout(Duration::from_secs(8), connection.accept_bi()).await??;
    let first = tokio::time::timeout(Duration::from_secs(8), read_frame(&mut read)).await??;
    let (tx, mut rx) = tokio::sync::mpsc::channel(96);
    let session = match hub.attach(&room, first, tx) {
        Ok(session) => session,
        Err(error) => {
            write_frame(
                &mut write,
                &ServerMessage::Error {
                    message: error.to_string(),
                },
            )
            .await?;
            write.finish()?;
            return Ok(());
        }
    };
    let read_loop = async {
        loop {
            let message =
                tokio::time::timeout(Duration::from_secs(8), read_frame(&mut read)).await??;
            if !session.handle(message) {
                return Ok(());
            }
        }
    };
    let write_loop = async {
        while let Some(message) = rx.recv().await {
            tokio::time::timeout(Duration::from_secs(2), write_frame(&mut write, &message))
                .await??;
        }
        Ok(())
    };
    tokio::select! { result = read_loop => result, result = write_loop => result }
}

async fn open_iroh(address: &str) -> Result<Link> {
    let (id, address) = address.split_once('@').context("Неверный адрес Iroh")?;
    let remote = EndpointAddr::new(id.parse()?).with_ip_addr(address.parse()?);
    let endpoint = endpoint(Ipv4Addr::UNSPECIFIED).await?;
    let connection =
        tokio::time::timeout(Duration::from_secs(5), endpoint.connect(remote, ALPN)).await??;
    let (mut write, mut read) = connection.open_bi().await?;
    let (out, outgoing) = async_channel::bounded(64);
    let (incoming, rx) = async_channel::bounded(96);
    tokio::spawn(async move {
        let read_loop = async {
            while let Ok(message) = read_frame(&mut read).await {
                if incoming.send(message).await.is_err() {
                    break;
                }
            }
        };
        let write_loop = async {
            while let Ok(message) = outgoing.recv().await {
                if write_frame(&mut write, &message).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! { _ = read_loop => {}, _ = write_loop => {} }
        connection.close(0u32.into(), b"done");
        endpoint.close().await;
    });
    Ok(Link { out, incoming: rx })
}

async fn open_websocket(url: &Url) -> Result<Link> {
    let (socket, _) = tokio::time::timeout(
        Duration::from_secs(6),
        tokio_tungstenite::connect_async_with_config(url.as_str(), None, true),
    )
    .await??;
    let (mut write, mut read) = socket.split();
    let (out, outgoing) = async_channel::bounded(64);
    let (incoming, rx) = async_channel::bounded(96);
    tokio::spawn(async move {
        let read_loop = async {
            while let Some(Ok(frame)) = read.next().await {
                match frame {
                    Message::Text(text) => {
                        if let Ok(message) = serde_json::from_str(&text)
                            && incoming.send(message).await.is_err()
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        };
        let write_loop = async {
            while let Ok(message) = outgoing.recv().await {
                let text = serde_json::to_string(&message).unwrap();
                if write.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! { _ = read_loop => {}, _ = write_loop => {} }
    });
    Ok(Link { out, incoming: rx })
}

async fn drive(invite: InviteLink, profile: Profile, context: Context) -> Result<()> {
    let mut resume = None;
    let mut retry_since: Option<Instant> = None;
    loop {
        let link = if let Some(address) = &invite.iroh {
            open_iroh(address).await
        } else {
            open_websocket(&invite.socket_url()).await
        };
        if let Ok(link) = link {
            let initial = match &resume {
                Some(key) => ClientMessage::Resume {
                    version: VERSION,
                    key: String::clone(key),
                },
                None => ClientMessage::Join {
                    version: VERSION,
                    key: invite.key.clone(),
                    profile: profile.clone(),
                },
            };
            if link.out.send(initial).await.is_ok() {
                match session(link, &context, &mut resume, &mut retry_since).await? {
                    true => return Ok(()),
                    false => event(&context.events, Event::Offline),
                }
            }
        } else if resume.is_none() {
            return Err(link.err().unwrap()).context("Нет связи с комнатой");
        }
        let since = retry_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= Duration::from_millis(RECONNECT_MS) {
            anyhow::bail!("Связь с комнатой потеряна");
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(700)) => {},
            input = context.input.recv() => {
                if matches!(input, Err(_) | Ok(Input::Leave)) { return Ok(()); }
            }
        }
    }
}

async fn session(
    link: Link,
    context: &Context,
    resume: &mut Option<String>,
    retry_since: &mut Option<Instant>,
) -> Result<bool> {
    let mut beat = tokio::time::interval(Duration::from_secs(2));
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut heard = Instant::now();
    let mut ping = (0u64, Instant::now());
    let mut ice = vec![];
    let mut pending = Vec::new();
    let mut voice: Option<voice::Voice> = None;
    loop {
        tokio::select! {
            message = link.incoming.recv() => {
                heard = Instant::now();
                match message {
                    Ok(ServerMessage::Welcome { resume: key, ice: config, command_floor }) => {
                        event(&context.events, Event::CommandFloor(command_floor));
                        *resume = Some(key);
                        *retry_since = None;
                        ice = config;
                    }
                    Ok(ServerMessage::State { snapshot }) => event(&context.events, Event::Snapshot(snapshot)),
                    Ok(ServerMessage::Pong { id }) if id == ping.0 =>
                        event(&context.events, Event::Latency(ping.1.elapsed().as_millis() as u64)),
                    Ok(ServerMessage::Signal { signal }) => {
                        if let Some(voice) = &voice { voice.signal(signal); }
                        else if pending.len() < 64 { pending.push(signal); }
                    }
                    Ok(ServerMessage::Error { message }) => anyhow::bail!("{message}"),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            input = context.input.recv() => match input {
                Ok(Input::Command(command)) => {
                    if link.out.try_send(ClientMessage::Command { command }).is_err() { break; }
                }
                Ok(Input::VoiceStart(seat)) => {
                    voice = None;
                    match voice::Voice::start(seat, ice.clone(), link.out.clone(), context.events.clone(), std::mem::take(&mut pending)).await {
                        Ok(new) => voice = Some(new),
                        Err(error) => event(&context.events, Event::Voice(VoiceState::Lost, Some(error.to_string()))),
                    }
                }
                Ok(Input::VoiceStop) => { drop(voice.take()); }
                Ok(Input::Mute(muted)) => {
                    if let Some(voice) = &voice { voice.mute(muted); }
                }
                Err(_) | Ok(Input::Leave) => {
                    let _ = link.out.send(ClientMessage::Leave).await;
                    return Ok(true);
                }
            },
            _ = beat.tick() => {
                if heard.elapsed() > Duration::from_secs(7) { break; }
                ping = (ping.0 + 1, Instant::now());
                if link.out.try_send(ClientMessage::Ping { id: ping.0 }).is_err() { break; }
            }
        }
    }
    if voice.is_some() {
        event(&context.events, Event::Voice(VoiceState::Lost, None));
    }
    Ok(false)
}
