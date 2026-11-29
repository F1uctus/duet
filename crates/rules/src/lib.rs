use duet_protocol::*;
use rand::{SeedableRng, rngs::SmallRng, seq::SliceRandom};
use std::collections::VecDeque;

pub mod dictionary;

pub trait GameRules {
    fn phase(&self) -> Phase;
    fn tick(&mut self, now_ms: u64) -> bool;
    fn command(&mut self, seat: Seat, command: Command, now_ms: u64) -> bool;
    fn view(&self, seat: Seat, now_ms: u64) -> Snapshot;
}

pub struct WordGame {
    rng: SmallRng,
    mode: Mode,
    settings: GameSettings,
    identity: String,
    played_at: u64,
    match_key: String,
    profiles: [Option<Profile>; 2],
    online: [bool; 2],
    lost_at: [Option<u64>; 2],
    voice: [VoiceState; 2],
    external_votes: [bool; 2],
    phase: Phase,
    pause: Option<PauseReason>,
    first: Seat,
    active: Seat,
    dictionary: Option<Vec<String>>,
    words: Vec<String>,
    outcomes: Vec<Outcome>,
    passes: [u32; 2],
    guesses: [u32; 2],
    round: u32,
    completed_rounds: u32,
    round_guesses: u8,
    deadline: u64,
    remaining_ms: u64,
    match_id: u64,
    revision: u64,
    recent_commands: [VecDeque<(u64, bool)>; 2],
}

impl WordGame {
    pub fn new(mode: Mode, settings: impl Into<GameSettings>, seed: u64) -> Self {
        let settings = settings.into();
        let first = if seed & 1 == 0 {
            Seat::Host
        } else {
            Seat::Guest
        };
        Self {
            rng: SmallRng::seed_from_u64(seed),
            mode,
            settings: if settings.is_valid() {
                settings
            } else {
                GameSettings::from(settings.difficulty)
            },
            identity: String::new(),
            played_at: 0,
            match_key: String::new(),
            first,
            active: first,
            profiles: [None, None],
            online: [false; 2],
            lost_at: [None; 2],
            voice: [VoiceState::Off; 2],
            external_votes: [false; 2],
            phase: Phase::Lobby,
            pause: None,
            dictionary: None,
            words: vec![],
            outcomes: vec![],
            passes: [0; 2],
            guesses: [0; 2],
            round: 0,
            completed_rounds: 0,
            round_guesses: 0,
            deadline: 0,
            remaining_ms: 0,
            match_id: 0,
            revision: 0,
            recent_commands: std::array::from_fn(|_| VecDeque::with_capacity(32)),
        }
    }

    pub fn with_identity(mut self, identity: String) -> Self {
        self.identity = identity;
        self
    }

    pub fn with_dictionary(mut self, words: Option<Vec<String>>) -> Self {
        self.dictionary = words;
        self
    }

    fn vocabulary(&self) -> &[String] {
        self.dictionary
            .as_deref()
            .unwrap_or_else(|| dictionary::default_words())
    }

    pub fn command_floor(&self, seat: Seat) -> u64 {
        self.recent_commands[seat.index()]
            .back()
            .map_or(0, |(id, _)| *id)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn set_player(&mut self, seat: Seat, profile: Profile, now: u64) {
        self.profiles[seat.index()] =
            Some(Profile::new(&profile.name, profile.avatar).for_seat(seat));
        self.connected(seat, true, now);
    }

    pub fn connected(&mut self, seat: Seat, online: bool, now: u64) {
        self.tick(now);
        let index = seat.index();
        if self.online[index] == online {
            return;
        }
        self.online[index] = online;
        self.lost_at[index] = (!online).then_some(now);
        if !online {
            if self.mode == Mode::Remote {
                self.voice[index] = VoiceState::Lost;
            }
            self.suspend(PauseReason::Connection, now);
        }
        self.revision += 1;
    }

    pub fn suspend(&mut self, reason: PauseReason, now: u64) {
        if self.phase == Phase::Playing {
            self.remaining_ms = self.deadline.saturating_sub(now);
            self.phase = Phase::Paused;
            self.pause = Some(reason);
            self.revision += 1;
        }
    }

    pub fn leave(&mut self, seat: Seat, now: u64) {
        self.connected(seat, false, now);
        if !matches!(
            self.phase,
            Phase::Lobby | Phase::Finished | Phase::Interrupted
        ) {
            self.phase = Phase::Interrupted;
            self.pause = None;
            self.revision += 1;
        }
    }

    fn voice_ready(&self) -> bool {
        self.mode != Mode::Remote
            || self.external_votes == [true; 2]
            || self.voice == [VoiceState::Live; 2]
    }

    fn ready(&self) -> bool {
        self.online == [true; 2] && self.voice_ready()
    }

    fn new_match(&mut self, now_ms: u64) {
        if self.match_id > 0 {
            self.first = self.first.other();
        }
        self.match_id += 1;
        self.played_at = now_ms / 1000;
        self.match_key = format!("{}-{}", self.identity, self.match_id);
        self.active = self.first;
        self.round = 1;
        self.completed_rounds = 0;
        self.guesses = [0; 2];
        self.passes = [0; 2];
        self.deal_words();
    }

    fn is_rounds(&self) -> bool {
        self.settings.format == Format::Rounds
    }

    fn deal_words(&mut self) {
        let count = self.settings.word_count();
        let vocabulary = self
            .dictionary
            .as_deref()
            .unwrap_or_else(|| dictionary::default_words());
        let (mut fresh, mut previous): (Vec<_>, Vec<_>) = vocabulary
            .iter()
            .partition(|word| !self.words.contains(word));
        let fresh_count = count.min(fresh.len());
        let (fresh, _) = fresh.partial_shuffle(&mut self.rng, fresh_count);
        let (repeated, _) = previous.partial_shuffle(&mut self.rng, count - fresh_count);
        self.words = fresh
            .iter()
            .chain(repeated.iter())
            .map(|word| (*word).clone())
            .collect();
        self.words.shuffle(&mut self.rng);
        self.outcomes.clear();
        self.round_guesses = 0;
        self.remaining_ms = 0;
        self.phase = Phase::Ready;
        self.pause = None;
    }

    fn finish_round(&mut self) {
        self.completed_rounds += 1;
        self.phase = Phase::RoundEnd;
        self.pause = None;
        self.remaining_ms = 0;
    }

    fn finish_turn(&mut self, outcome: Outcome) {
        if outcome == Outcome::Guessed {
            self.guesses[self.active.other().index()] += 1;
            self.round_guesses += 1;
        } else {
            self.passes[self.active.index()] += 1;
        }
        self.outcomes.push(outcome);
        if self.is_rounds() {
            if self.outcomes.len() == self.words.len() {
                self.finish_round();
            }
            return;
        }
        self.active = self.active.other();
        self.phase = if self.outcomes.len() == self.words.len() {
            Phase::Finished
        } else {
            Phase::Ready
        };
        self.pause = None;
        self.remaining_ms = 0;
    }

    fn apply(&mut self, seat: Seat, action: Action, now: u64) -> bool {
        let host = seat == Seat::Host;
        let active = seat == self.active;
        match action {
            Action::StartMatch
                if host
                    && self.phase == Phase::Lobby
                    && self.ready()
                    && self.settings.word_count() <= self.vocabulary().len() =>
            {
                self.new_match(now)
            }
            Action::Rematch if host && self.phase == Phase::Finished && self.ready() => {
                self.new_match(now)
            }
            Action::SetSettings(settings)
                if host
                    && self.phase == Phase::Lobby
                    && settings.is_valid()
                    && settings.word_count() <= self.vocabulary().len() =>
            {
                self.settings = settings;
            }
            Action::NextRound
                if self.is_rounds() && self.phase == Phase::RoundEnd && self.ready() =>
            {
                self.round += 1;
                self.active = self.active.other();
                self.deal_words();
            }
            Action::FinishMatch if self.is_rounds() && self.phase == Phase::RoundEnd => {
                self.phase = Phase::Finished;
            }
            Action::StartTurn if active && self.phase == Phase::Ready && self.ready() => {
                self.deadline = now + self.settings.seconds() * 1000;
                self.phase = Phase::Playing;
            }
            Action::ResumeTurn if active && self.phase == Phase::Paused && self.ready() => {
                self.deadline = now + self.remaining_ms;
                self.phase = Phase::Playing;
                self.pause = None;
            }
            Action::Guessed if active && self.phase == Phase::Playing && self.ready() => {
                self.finish_turn(Outcome::Guessed)
            }
            Action::Pass if active && self.phase == Phase::Playing && self.ready() => {
                self.finish_turn(Outcome::Passed)
            }
            Action::Voice(state) if self.mode == Mode::Remote => {
                self.voice[seat.index()] = state;
                if !self.voice_ready() {
                    self.suspend(PauseReason::Voice, now);
                }
            }
            Action::ExternalVoice(accepts) if self.mode == Mode::Remote => {
                self.external_votes[seat.index()] = accepts;
                if !self.voice_ready() {
                    self.suspend(PauseReason::Voice, now);
                }
            }
            _ => return false,
        }
        self.revision += 1;
        true
    }
}

impl GameRules for WordGame {
    fn phase(&self) -> Phase {
        self.phase
    }

    fn tick(&mut self, now: u64) -> bool {
        if self.phase == Phase::Playing && now >= self.deadline {
            if self.is_rounds() {
                self.finish_round();
            } else {
                self.finish_turn(Outcome::TimedOut);
            }
            self.revision += 1;
            return true;
        }
        if matches!(
            self.phase,
            Phase::Playing | Phase::Ready | Phase::Paused | Phase::RoundEnd
        ) && self
            .lost_at
            .iter()
            .flatten()
            .any(|since| now.saturating_sub(*since) >= RECONNECT_MS)
        {
            self.phase = Phase::Interrupted;
            self.pause = None;
            self.revision += 1;
            return true;
        }
        false
    }

    fn command(&mut self, seat: Seat, command: Command, now: u64) -> bool {
        self.tick(now);
        let index = seat.index();
        if self.recent_commands[index]
            .back()
            .is_some_and(|(id, _)| command.id <= *id)
        {
            return self.recent_commands[index]
                .iter()
                .find(|(id, _)| command.id == *id)
                .is_some_and(|(_, applied)| *applied);
        }
        let room_action = matches!(command.action, Action::Voice(_));
        let current = command.match_id == self.match_id
            && command.round == self.round
            && command.turn == self.outcomes.len();
        let applied =
            self.online[index] && (room_action || current) && self.apply(seat, command.action, now);
        if self.recent_commands[index].len() == 32 {
            self.recent_commands[index].pop_front();
        }
        self.recent_commands[index].push_back((command.id, applied));
        applied
    }

    fn view(&self, seat: Seat, now: u64) -> Snapshot {
        let turn = self.outcomes.len();
        let winner = if matches!(self.phase, Phase::RoundEnd | Phase::Finished) {
            let order = if self.is_rounds() {
                self.guesses[0].cmp(&self.guesses[1])
            } else {
                self.passes[1].cmp(&self.passes[0])
            };
            match order {
                std::cmp::Ordering::Greater => Some(Seat::Host),
                std::cmp::Ordering::Less => Some(Seat::Guest),
                std::cmp::Ordering::Equal => None,
            }
        } else {
            None
        };
        Snapshot {
            match_id: self.match_id,
            revision: self.revision,
            mode: self.mode,
            settings: self.settings,
            dictionary_size: self.dictionary.as_ref().map(|words| words.len()),
            played_at: self.played_at,
            match_key: self.match_key.clone(),
            phase: self.phase,
            seat,
            active: self.active,
            profiles: self.profiles.clone(),
            online: self.online,
            turn,
            round: self.round,
            completed_rounds: self.completed_rounds,
            round_guesses: self.round_guesses,
            guesses: self.guesses,
            initials: self
                .words
                .iter()
                .map(|w| w.chars().next().unwrap().to_uppercase().next().unwrap())
                .collect(),
            outcomes: self.outcomes.clone(),
            passes: self.passes,
            winner,
            word: (self.phase == Phase::Playing && seat == self.active)
                .then(|| self.words[turn].to_string()),
            remaining_ms: match self.phase {
                Phase::Playing => self.deadline.saturating_sub(now),
                Phase::Paused => self.remaining_ms,
                _ => 0,
            },
            pause: self.pause,
            voice: self.voice,
            external_votes: self.external_votes,
        }
    }
}

#[cfg(test)]
mod tests;
