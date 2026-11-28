use duet_protocol::*;
use rand::{SeedableRng, rngs::SmallRng, seq::SliceRandom};
use std::collections::VecDeque;

pub trait GameRules {
    fn phase(&self) -> Phase;
    fn tick(&mut self, now_ms: u64) -> bool;
    fn command(&mut self, seat: Seat, command: Command, now_ms: u64) -> bool;
    fn view(&self, seat: Seat, now_ms: u64) -> Snapshot;
}

pub struct WordGame {
    rng: SmallRng,
    mode: Mode,
    difficulty: Difficulty,
    profiles: [Option<Profile>; 2],
    online: [bool; 2],
    lost_at: [Option<u64>; 2],
    voice: [VoiceState; 2],
    external_votes: [bool; 2],
    phase: Phase,
    pause: Option<PauseReason>,
    first: Seat,
    active: Seat,
    words: Vec<&'static str>,
    outcomes: Vec<Outcome>,
    passes: [u8; 2],
    deadline: u64,
    remaining_ms: u64,
    match_id: u64,
    revision: u64,
    recent_commands: [VecDeque<(u64, bool)>; 2],
}

impl WordGame {
    pub fn new(mode: Mode, difficulty: Difficulty, seed: u64) -> Self {
        let first = if seed & 1 == 0 {
            Seat::Host
        } else {
            Seat::Guest
        };
        Self {
            rng: SmallRng::seed_from_u64(seed),
            mode,
            difficulty,
            first,
            active: first,
            profiles: [None, None],
            online: [false; 2],
            lost_at: [None; 2],
            voice: [VoiceState::Off; 2],
            external_votes: [false; 2],
            phase: Phase::Lobby,
            pause: None,
            words: vec![],
            outcomes: vec![],
            passes: [0; 2],
            deadline: 0,
            remaining_ms: 0,
            match_id: 0,
            revision: 0,
            recent_commands: std::array::from_fn(|_| VecDeque::with_capacity(32)),
        }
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

    fn new_match(&mut self) {
        if self.match_id > 0 {
            self.first = self.first.other();
        }
        self.match_id += 1;
        self.active = self.first;
        let mut dictionary: Vec<_> = include_str!("../words.txt").lines().collect();
        dictionary.shuffle(&mut self.rng);
        dictionary.truncate(TURN_COUNT);
        self.words = dictionary;
        self.outcomes.clear();
        self.passes = [0; 2];
        self.remaining_ms = 0;
        self.phase = Phase::Ready;
        self.pause = None;
    }

    fn finish_turn(&mut self, outcome: Outcome) {
        if outcome != Outcome::Guessed {
            self.passes[self.active.index()] += 1;
        }
        self.outcomes.push(outcome);
        self.active = self.active.other();
        self.phase = if self.outcomes.len() == TURN_COUNT {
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
            Action::StartMatch if host && self.phase == Phase::Lobby && self.ready() => {
                self.new_match()
            }
            Action::Rematch if host && self.phase == Phase::Finished && self.ready() => {
                self.new_match()
            }
            Action::SetDifficulty(difficulty) if host && self.phase == Phase::Lobby => {
                self.difficulty = difficulty
            }
            Action::StartTurn if active && self.phase == Phase::Ready && self.ready() => {
                self.deadline = now + self.difficulty.seconds() * 1000;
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
            self.finish_turn(Outcome::TimedOut);
            self.revision += 1;
            return true;
        }
        if matches!(self.phase, Phase::Playing | Phase::Ready | Phase::Paused)
            && self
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
        let current = command.match_id == self.match_id && command.turn == self.outcomes.len();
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
        let winner = if self.phase == Phase::Finished {
            match self.passes[0].cmp(&self.passes[1]) {
                std::cmp::Ordering::Less => Some(Seat::Host),
                std::cmp::Ordering::Greater => Some(Seat::Guest),
                std::cmp::Ordering::Equal => None,
            }
        } else {
            None
        };
        Snapshot {
            match_id: self.match_id,
            revision: self.revision,
            mode: self.mode,
            difficulty: self.difficulty,
            phase: self.phase,
            seat,
            active: self.active,
            profiles: self.profiles.clone(),
            online: self.online,
            turn,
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
