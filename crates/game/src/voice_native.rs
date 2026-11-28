use super::*;
use kessel_audio::{AudioEngine, EngineConfig, RecvFrame};
use std::sync::Arc;
use webrtc::{
    api::{
        APIBuilder,
        media_engine::{MIME_TYPE_OPUS, MediaEngine},
    },
    ice_transport::{ice_candidate::RTCIceCandidateInit, ice_server::RTCIceServer},
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState,
        policy::ice_transport_policy::RTCIceTransportPolicy,
        sdp::session_description::RTCSessionDescription, signaling_state::RTCSignalingState,
    },
    rtp::{header::Header, packet::Packet},
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::{TrackLocalWriter, track_local_static_rtp::TrackLocalStaticRTP},
};

pub struct Voice {
    audio: Arc<AudioEngine>,
    peer: Arc<RTCPeerConnection>,
    signal: Sender<Signal>,
    tasks: Vec<Abort>,
}

impl Voice {
    pub async fn start(
        seat: Seat,
        ice: Vec<IceServer>,
        out: Sender<ClientMessage>,
        events: Sender<Event>,
        pending: Vec<Signal>,
    ) -> Result<Self> {
        let mut media = MediaEngine::default();
        media.register_default_codecs()?;
        let api = APIBuilder::new().with_media_engine(media).build();
        let ice_servers = ice
            .into_iter()
            .map(|s| RTCIceServer {
                urls: s.urls,
                username: s.username,
                credential: s.credential,
            })
            .collect();
        let peer = Arc::new(
            api.new_peer_connection(RTCConfiguration {
                ice_servers,
                ice_transport_policy: if std::env::var_os("DUET_FORCE_RELAY").is_some() {
                    RTCIceTransportPolicy::Relay
                } else {
                    RTCIceTransportPolicy::All
                },
                ..Default::default()
            })
            .await?,
        );
        let track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.into(),
                clock_rate: 48000,
                channels: 2,
                sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
                ..Default::default()
            },
            "voice".into(),
            "duet".into(),
        ));
        let sender = peer.add_track(track.clone()).await?;
        let audio = Arc::new(AudioEngine::start(engine_config())?);
        audio.add_participant(1);
        let signal_out = out.clone();
        peer.on_ice_candidate(Box::new(move |candidate| {
            let signal_out = signal_out.clone();
            Box::pin(async move {
                if let Some(candidate) = candidate
                    && let Ok(candidate) = candidate.to_json()
                {
                    send(
                        &signal_out,
                        Signal::Ice {
                            candidate: candidate.candidate,
                            mid: candidate.sdp_mid,
                            line: candidate.sdp_mline_index,
                        },
                    );
                }
            })
        }));
        let state_events = events.clone();
        peer.on_peer_connection_state_change(Box::new(move |state| {
            let events = state_events.clone();
            Box::pin(async move {
                match state {
                    RTCPeerConnectionState::Connected => {
                        event(&events, Event::Voice(VoiceState::Live, None))
                    }
                    RTCPeerConnectionState::Disconnected | RTCPeerConnectionState::Failed => event(
                        &events,
                        Event::Voice(VoiceState::Lost, Some("Голосовая связь прервалась".into())),
                    ),
                    _ => {}
                }
            })
        }));
        let playback = audio.clone();
        peer.on_track(Box::new(move |track, _, _| {
            let audio = playback.clone();
            Box::pin(async move {
                while let Ok((packet, _)) = track.read_rtp().await {
                    audio.push(RecvFrame {
                        participant: 1,
                        payload: packet.payload,
                        seq: packet.header.sequence_number,
                        ts48k: packet.header.timestamp,
                        arrival: Instant::now(),
                    });
                }
            })
        }));
        let frames = audio.capture_frames();
        let capture_peer = peer.clone();
        let capture = Abort(tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(8));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut sequence: u16 = rand::random();
            loop {
                tick.tick().await;
                while let Some(frame) = frames.try_recv() {
                    if capture_peer.connection_state() != RTCPeerConnectionState::Connected {
                        continue;
                    }
                    let packet = Packet {
                        header: Header {
                            version: 2,
                            sequence_number: sequence,
                            timestamp: frame.ts48k,
                            ..Default::default()
                        },
                        payload: frame.payload,
                    };
                    sequence = sequence.wrapping_add(1);
                    let _ = track.write_rtp(&packet).await;
                }
            }
        }));
        let rtcp = Abort(tokio::spawn(async move {
            let mut buffer = [0; 1500];
            while sender.read(&mut buffer).await.is_ok() {}
        }));
        let (signal, read) = async_channel::bounded(96);
        let control = peer.clone();
        let negotiation = Abort(tokio::spawn(async move {
            if let Err(error) = negotiate(control, seat, out, pending, read).await {
                event(
                    &events,
                    Event::Voice(
                        VoiceState::Lost,
                        Some(format!("Ошибка голосового соединения. {error}")),
                    ),
                );
            }
        }));
        Ok(Self {
            audio,
            peer,
            signal,
            tasks: vec![capture, rtcp, negotiation],
        })
    }

    pub fn signal(&self, signal: Signal) {
        let _ = self.signal.try_send(signal);
    }
    pub fn mute(&self, muted: bool) {
        self.audio.set_capture(!muted);
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.tasks.clear();
        let peer = self.peer.clone();
        let audio = self.audio.clone();
        tokio::spawn(async move {
            audio.shutdown();
            let _ = peer.close().await;
            #[cfg(target_os = "ios")]
            unsafe {
                crate::platform::duet_release_audio_session()
            };
        });
    }
}

fn engine_config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.initial_ts48k = rand::random();
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        config.backend =
            kessel_audio::Backend::OsVoiceProcessing(kessel_audio::OsVoiceConfig::default());
    }
    config
}

fn send(out: &Sender<ClientMessage>, signal: Signal) {
    let _ = out.try_send(ClientMessage::Signal { signal });
}

async fn offer(peer: &RTCPeerConnection, out: &Sender<ClientMessage>) -> Result<()> {
    if peer.signaling_state() == RTCSignalingState::HaveLocalOffer {
        if let Some(description) = peer.local_description().await {
            send(
                out,
                Signal::Offer {
                    sdp: description.sdp,
                },
            );
        }
        return Ok(());
    }
    let restart = peer.local_description().await.is_some();
    let description = peer
        .create_offer(Some(
            webrtc::peer_connection::offer_answer_options::RTCOfferOptions {
                ice_restart: restart,
                ..Default::default()
            },
        ))
        .await?;
    let sdp = description.sdp.clone();
    peer.set_local_description(description).await?;
    send(out, Signal::Offer { sdp });
    Ok(())
}

async fn negotiate(
    peer: Arc<RTCPeerConnection>,
    seat: Seat,
    out: Sender<ClientMessage>,
    pending: Vec<Signal>,
    read: Receiver<Signal>,
) -> Result<()> {
    let mut candidates = Vec::new();
    let mut pending = std::collections::VecDeque::from(pending);
    if seat == Seat::Host {
        pending.retain(|signal| !matches!(signal, Signal::Reset));
        offer(&peer, &out).await?;
    } else if !pending
        .iter()
        .any(|signal| matches!(signal, Signal::Offer { .. }))
    {
        send(&out, Signal::Reset);
    }
    loop {
        let signal = match pending.pop_front() {
            Some(signal) => signal,
            None => read.recv().await?,
        };
        match signal {
            Signal::Offer { sdp } if seat == Seat::Guest => {
                peer.set_remote_description(RTCSessionDescription::offer(sdp)?)
                    .await?;
                let answer = peer.create_answer(None).await?;
                let sdp = answer.sdp.clone();
                peer.set_local_description(answer).await?;
                send(&out, Signal::Answer { sdp });
            }
            Signal::Answer { sdp }
                if seat == Seat::Host
                    && peer.signaling_state() == RTCSignalingState::HaveLocalOffer =>
            {
                peer.set_remote_description(RTCSessionDescription::answer(sdp)?)
                    .await?
            }
            Signal::Ice {
                candidate,
                mid,
                line,
            } => {
                let init = RTCIceCandidateInit {
                    candidate,
                    sdp_mid: mid,
                    sdp_mline_index: line,
                    username_fragment: None,
                };
                if candidates.len() < 64 {
                    candidates.push(init);
                }
            }
            Signal::Reset if seat == Seat::Host => offer(&peer, &out).await?,
            _ => {}
        }
        if peer.remote_description().await.is_some() {
            for candidate in candidates.drain(..) {
                let _ = peer.add_ice_candidate(candidate).await;
            }
        }
    }
}
