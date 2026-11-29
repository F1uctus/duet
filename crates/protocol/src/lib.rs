use std::num::NonZeroU8;

use serde::{Deserialize, Serialize};
use url::Url;

pub const VERSION: u8 = 2;
pub const TURN_COUNT: usize = 10;
pub const RECONNECT_MS: u64 = 60_000;
pub const GAME_ID: &str = "guess-word";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub avatar: u8,
}

impl Profile {
    pub fn new(name: &str, avatar: u8) -> Self {
        Self {
            name: name
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(24)
                .collect(),
            avatar: avatar % 8,
        }
    }

    pub fn for_seat(mut self, seat: Seat) -> Self {
        if self.name.is_empty() {
            self.name = format!("Игрок {}", seat.index() + 1);
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seat {
    Host,
    Guest,
}

impl Seat {
    pub const ALL: [Self; 2] = [Self::Host, Self::Guest];
    pub const fn index(self) -> usize {
        match self {
            Self::Host => 0,
            Self::Guest => 1,
        }
    }
    pub const fn other(self) -> Self {
        match self {
            Self::Host => Self::Guest,
            Self::Guest => Self::Host,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Difficulty {
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub const ALL: [Self; 3] = [Self::Easy, Self::Normal, Self::Hard];
    pub const fn seconds(self) -> u64 {
        match self {
            Self::Easy => 60,
            Self::Normal => 45,
            Self::Hard => 30,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[default]
    Alternating,
    Rounds,
}

pub const ROUND_SIZES: [u8; 3] = [5, 10, 15];

fn default_round_size() -> NonZeroU8 {
    NonZeroU8::new(10).unwrap()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameSettings {
    pub difficulty: Difficulty,
    pub format: Format,
    round_words: NonZeroU8,
}

impl Default for GameSettings {
    fn default() -> Self {
        Self {
            difficulty: Difficulty::Normal,
            format: Format::Alternating,
            round_words: default_round_size(),
        }
    }
}

impl From<Difficulty> for GameSettings {
    fn from(difficulty: Difficulty) -> Self {
        Self {
            difficulty,
            ..Self::default()
        }
    }
}

impl GameSettings {
    pub fn word_count(self) -> usize {
        match self.format {
            Format::Alternating => TURN_COUNT,
            Format::Rounds => usize::from(self.round_words.get()),
        }
    }

    pub fn seconds(self) -> u64 {
        let base = self.difficulty.seconds();
        match self.format {
            Format::Alternating => base,
            Format::Rounds => base * 2,
        }
    }

    pub fn is_valid(self) -> bool {
        ROUND_SIZES.contains(&self.round_words.get())
    }

    pub fn set_round_size(&mut self, words: u8) {
        if ROUND_SIZES.contains(&words) {
            self.round_words = NonZeroU8::new(words).unwrap();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Shared,
    Lan,
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Lobby,
    Ready,
    Playing,
    Paused,
    RoundEnd,
    Finished,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Guessed,
    Passed,
    TimedOut,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceState {
    #[default]
    Off,
    Connecting,
    Live,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PauseReason {
    Connection,
    Voice,
    Background,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub match_id: u64,
    pub revision: u64,
    pub mode: Mode,
    pub settings: GameSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_size: Option<usize>,
    pub played_at: u64,
    pub match_key: String,
    pub phase: Phase,
    pub seat: Seat,
    pub active: Seat,
    pub profiles: [Option<Profile>; 2],
    pub online: [bool; 2],
    pub turn: usize,
    pub round: u32,
    pub completed_rounds: u32,
    pub round_guesses: u8,
    pub guesses: [u32; 2],
    pub initials: Vec<char>,
    pub outcomes: Vec<Outcome>,
    pub passes: [u32; 2],
    pub winner: Option<Seat>,
    pub word: Option<String>,
    pub remaining_ms: u64,
    pub pause: Option<PauseReason>,
    pub voice: [VoiceState; 2],
    pub external_votes: [bool; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    StartMatch,
    StartTurn,
    Guessed,
    Pass,
    ResumeTurn,
    Rematch,
    SetSettings(GameSettings),
    NextRound,
    FinishMatch,
    Voice(VoiceState),
    ExternalVoice(bool),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Command {
    pub id: u64,
    pub match_id: u64,
    pub turn: usize,
    pub round: u32,
    pub action: Action,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IceServer {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Signal {
    Offer {
        sdp: String,
    },
    Answer {
        sdp: String,
    },
    Ice {
        candidate: String,
        mid: Option<String>,
        line: Option<u16>,
    },
    Reset,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Join {
        version: u8,
        key: String,
        profile: Profile,
    },
    Resume {
        version: u8,
        key: String,
    },
    Command {
        command: Command,
    },
    Signal {
        signal: Signal,
    },
    Ping {
        id: u64,
    },
    Leave,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Welcome {
        resume: String,
        ice: Vec<IceServer>,
        command_floor: u64,
    },
    State {
        snapshot: Box<Snapshot>,
    },
    Ack {
        id: u64,
        applied: bool,
    },
    Signal {
        signal: Signal,
    },
    Pong {
        id: u64,
    },
    Error {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoomRequest {
    pub version: u8,
    #[serde(flatten)]
    pub settings: GameSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoomInvite {
    pub room: String,
    pub host: String,
    pub guest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_size: Option<usize>,
}

#[derive(Debug)]
pub struct InviteLink {
    pub base: Url,
    pub room: String,
    pub key: String,
    pub iroh: Option<String>,
}

impl InviteLink {
    pub fn parse(input: &str) -> Option<Self> {
        let mut base = Url::parse(input.trim()).ok()?;
        if !matches!(base.scheme(), "http" | "https")
            || !base.has_host()
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return None;
        }
        let mut room = String::new();
        let mut key = String::new();
        let mut iroh = None;
        for (name, value) in url::form_urlencoded::parse(base.fragment()?.as_bytes()) {
            match name.as_ref() {
                "room" => room = value.into_owned(),
                "key" => key = value.into_owned(),
                "iroh" => iroh = Some(value.into_owned()),
                _ => {}
            }
        }
        if ![&room, &key].iter().all(|value| {
            !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        }) {
            return None;
        }
        base.set_fragment(None);
        base.set_query(None);
        base.set_path("/");
        Some(Self {
            base,
            room,
            key,
            iroh,
        })
    }

    pub fn make(base: &Url, room: &str, key: &str, iroh: Option<&str>) -> String {
        let mut url = base.clone();
        let mut fragment = url::form_urlencoded::Serializer::new(String::new());
        fragment.append_pair("room", room).append_pair("key", key);
        if let Some(value) = iroh {
            fragment.append_pair("iroh", value);
        }
        url.set_fragment(Some(&fragment.finish()));
        url.into()
    }

    pub fn socket_url(&self) -> Url {
        let mut url = self.base.clone();
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).expect("HTTP URL");
        url.path_segments_mut()
            .expect("HTTP URL")
            .clear()
            .extend(["room", &self.room, "ws"]);
        url
    }
}
