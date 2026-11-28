use super::*;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    HtmlAudioElement, MediaStream, MediaStreamConstraints, MediaStreamTrack, RtcConfiguration,
    RtcIceCandidateInit, RtcIceServer, RtcPeerConnection, RtcPeerConnectionIceEvent,
    RtcPeerConnectionState, RtcSdpType, RtcSessionDescriptionInit, RtcSignalingState,
    RtcTrackEvent,
};

pub struct Voice {
    peer: RtcPeerConnection,
    track: MediaStreamTrack,
    player: HtmlAudioElement,
    input: Sender<Signal>,
    _ice: Closure<dyn FnMut(RtcPeerConnectionIceEvent)>,
    _state: Closure<dyn FnMut(web_sys::Event)>,
    _track: Closure<dyn FnMut(RtcTrackEvent)>,
}

impl Voice {
    pub async fn start(
        seat: Seat,
        ice: Vec<IceServer>,
        socket: WebSocket,
        events: Sender<Event>,
        pending: Vec<Signal>,
    ) -> Result<Self, String> {
        Self::open(seat, ice, socket, events, pending)
            .await
            .map_err(|error| {
                let detail = js_sys::Reflect::get(&error, &JsValue::from_str("message"))
                    .ok()
                    .and_then(|m| m.as_string())
                    .or_else(|| error.as_string())
                    .unwrap_or_default();
                format!("Не удалось подключить микрофон или голос. {detail}")
            })
    }

    async fn open(
        seat: Seat,
        ice: Vec<IceServer>,
        socket: WebSocket,
        events: Sender<Event>,
        pending: Vec<Signal>,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Окно недоступно")?;
        let constraints = MediaStreamConstraints::new();
        constraints.set_audio(&JsValue::TRUE);
        let stream: MediaStream = JsFuture::from(
            window
                .navigator()
                .media_devices()?
                .get_user_media_with_constraints(&constraints)?,
        )
        .await?
        .dyn_into()?;
        let track: MediaStreamTrack = stream.get_audio_tracks().get(0).dyn_into()?;
        let config = RtcConfiguration::new();
        let servers = js_sys::Array::new();
        for server in ice {
            let rtc = RtcIceServer::new();
            let urls = js_sys::Array::new();
            for url in server.urls {
                urls.push(&JsValue::from_str(&url));
            }
            rtc.set_urls(&urls);
            rtc.set_username(&server.username);
            rtc.set_credential(&server.credential);
            servers.push(&rtc);
        }
        config.set_ice_servers(&servers);
        if window
            .location()
            .search()
            .unwrap_or_default()
            .contains("relay=1")
        {
            config.set_ice_transport_policy(web_sys::RtcIceTransportPolicy::Relay);
        }
        let peer = match RtcPeerConnection::new_with_configuration(&config) {
            Ok(peer) => peer,
            Err(error) => {
                track.stop();
                return Err(error);
            }
        };
        peer.add_track_0(&track, &stream);
        let player = HtmlAudioElement::new()?;
        player.set_autoplay(true);
        let transport = socket.clone();
        let local_ice = Closure::<dyn FnMut(RtcPeerConnectionIceEvent)>::new(
            move |event: RtcPeerConnectionIceEvent| {
                if let Some(candidate) = event.candidate() {
                    signal(
                        &transport,
                        Signal::Ice {
                            candidate: candidate.candidate(),
                            mid: candidate.sdp_mid(),
                            line: candidate.sdp_m_line_index(),
                        },
                    );
                }
            },
        );
        let check = peer.clone();
        let states = events.clone();
        let state =
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_| match check.connection_state() {
                RtcPeerConnectionState::Connected => {
                    event(&states, Event::Voice(VoiceState::Live, None))
                }
                RtcPeerConnectionState::Disconnected | RtcPeerConnectionState::Failed => event(
                    &states,
                    Event::Voice(VoiceState::Lost, Some("Голосовая связь прервалась".into())),
                ),
                _ => {}
            });
        let output = player.clone();
        let report = events.clone();
        let remote_track = Closure::<dyn FnMut(RtcTrackEvent)>::new(move |event: RtcTrackEvent| {
            let media = event
                .streams()
                .get(0)
                .dyn_into::<MediaStream>()
                .ok()
                .or_else(|| {
                    let stream = MediaStream::new().ok()?;
                    stream.add_track(&event.track());
                    Some(stream)
                });
            output.set_src_object(media.as_ref());
            if let Ok(play) = output.play() {
                let events = report.clone();
                spawn_local(async move {
                    if JsFuture::from(play).await.is_err() {
                        super::event(
                            &events,
                            Event::Voice(
                                VoiceState::Lost,
                                Some(
                                    "Браузер остановил воспроизведение. Подключите голос снова."
                                        .into(),
                                ),
                            ),
                        );
                    }
                });
            }
        });
        peer.set_onicecandidate(Some(local_ice.as_ref().unchecked_ref()));
        peer.set_onconnectionstatechange(Some(state.as_ref().unchecked_ref()));
        peer.set_ontrack(Some(remote_track.as_ref().unchecked_ref()));
        let (input, read) = async_channel::bounded(96);
        let control = peer.clone();
        spawn_local(async move {
            if let Err(error) = negotiate(control, seat, socket, pending, read).await {
                event(
                    &events,
                    Event::Voice(
                        VoiceState::Lost,
                        Some(
                            error
                                .as_string()
                                .unwrap_or_else(|| "Ошибка голосового подключения".into()),
                        ),
                    ),
                );
            }
        });
        Ok(Self {
            peer,
            track,
            player,
            input,
            _ice: local_ice,
            _state: state,
            _track: remote_track,
        })
    }

    pub fn mute(&self, muted: bool) {
        self.track.set_enabled(!muted);
    }
    pub fn signal(&self, signal: Signal) {
        let _ = self.input.try_send(signal);
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.input.close();
        self.peer.set_onicecandidate(None);
        self.peer.set_onconnectionstatechange(None);
        self.peer.set_ontrack(None);
        self.peer.close();
        self.track.stop();
        self.player.set_src_object(None);
    }
}

fn signal(socket: &WebSocket, signal: Signal) {
    let _ =
        socket.send_with_str(&serde_json::to_string(&ClientMessage::Signal { signal }).unwrap());
}

async fn negotiate(
    peer: RtcPeerConnection,
    seat: Seat,
    socket: WebSocket,
    pending: Vec<Signal>,
    read: Receiver<Signal>,
) -> Result<(), JsValue> {
    let mut queue = std::collections::VecDeque::from(pending);
    let mut candidates = Vec::new();
    let mut remote = false;
    if seat == Seat::Host {
        offer(&peer, &socket).await?;
    } else if !queue
        .iter()
        .any(|signal| matches!(signal, Signal::Offer { .. }))
    {
        signal(&socket, Signal::Reset);
    }
    loop {
        let message = match queue.pop_front() {
            Some(message) => message,
            None => match read.recv().await {
                Ok(message) => message,
                Err(_) => return Ok(()),
            },
        };
        match message {
            Signal::Offer { sdp } if seat == Seat::Guest => {
                description(&peer, RtcSdpType::Offer, &sdp).await?;
                remote = true;
                let answer = JsFuture::from(peer.create_answer()).await?;
                let init: RtcSessionDescriptionInit = answer.unchecked_into();
                JsFuture::from(peer.set_local_description(&init)).await?;
                let sdp = js_sys::Reflect::get(init.as_ref(), &"sdp".into())?
                    .as_string()
                    .ok_or("Нет SDP ответа")?;
                signal(&socket, Signal::Answer { sdp });
            }
            Signal::Answer { sdp }
                if seat == Seat::Host
                    && peer.signaling_state() == RtcSignalingState::HaveLocalOffer =>
            {
                description(&peer, RtcSdpType::Answer, &sdp).await?;
                remote = true;
            }
            Signal::Ice {
                candidate,
                mid,
                line,
            } => {
                let init = RtcIceCandidateInit::new(&candidate);
                init.set_sdp_mid(mid.as_deref());
                init.set_sdp_m_line_index(line);
                if candidates.len() < 64 {
                    candidates.push(init);
                }
            }
            Signal::Reset if seat == Seat::Host => offer(&peer, &socket).await?,
            _ => {}
        }
        if remote {
            for candidate in candidates.drain(..) {
                let _ = JsFuture::from(
                    peer.add_ice_candidate_with_opt_rtc_ice_candidate_init(Some(&candidate)),
                )
                .await;
            }
        }
    }
}

async fn description(peer: &RtcPeerConnection, kind: RtcSdpType, sdp: &str) -> Result<(), JsValue> {
    let init = RtcSessionDescriptionInit::new(kind);
    init.set_sdp(sdp);
    JsFuture::from(peer.set_remote_description(&init)).await?;
    Ok(())
}

async fn offer(peer: &RtcPeerConnection, socket: &WebSocket) -> Result<(), JsValue> {
    if peer.signaling_state() != RtcSignalingState::Stable {
        return Ok(());
    }
    let value = JsFuture::from(peer.create_offer()).await?;
    let init: RtcSessionDescriptionInit = value.unchecked_into();
    JsFuture::from(peer.set_local_description(&init)).await?;
    let sdp = js_sys::Reflect::get(init.as_ref(), &"sdp".into())?
        .as_string()
        .ok_or("Нет SDP предложения")?;
    signal(socket, Signal::Offer { sdp });
    Ok(())
}
