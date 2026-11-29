use duet_protocol::{Format, GAME_ID, GameSettings, Mode, Phase, Profile, Seat, Snapshot};
use serde::{Deserialize, Serialize};

const PAGE_SIZE: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub key: String,
    pub game: String,
    pub played_at: u64,
    pub mode: Mode,
    pub settings: GameSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_size: Option<usize>,
    pub words: usize,
    pub seconds: u64,
    pub players: [Profile; 2],
    pub guesses: [u32; 2],
    pub passes: [u32; 2],
    pub rounds: u32,
    pub winner: Option<Seat>,
    pub phase: Phase,
}

impl Record {
    pub fn from_snapshot(view: &Snapshot) -> Option<Self> {
        if !matches!(
            view.phase,
            Phase::RoundEnd | Phase::Finished | Phase::Interrupted
        ) || view.match_id == 0
        {
            return None;
        }
        let [Some(first), Some(second)] = &view.profiles else {
            return None;
        };
        let already_ranked = matches!(view.phase, Phase::RoundEnd | Phase::Finished);
        Some(Self {
            key: view.match_key.clone(),
            game: GAME_ID.to_owned(),
            played_at: view.played_at,
            mode: view.mode,
            settings: view.settings,
            dictionary_size: view.dictionary_size,
            words: view.settings.word_count(),
            seconds: view.settings.seconds(),
            players: [first.clone(), second.clone()],
            guesses: view.guesses,
            passes: view.passes,
            rounds: view.completed_rounds,
            winner: if already_ranked { view.winner } else { None },
            phase: view.phase,
        })
    }

    pub fn date(&self) -> String {
        i64::try_from(self.played_at)
            .ok()
            .and_then(chrono::DateTime::from_timestamp_secs)
            .map(|date| date.format("%d.%m.%Y · %H:%M UTC").to_string())
            .unwrap_or_else(|| "Дата недоступна".into())
    }

    pub fn title(&self) -> &str {
        match self.game.as_str() {
            GAME_ID => "Угадай слово",
            other => other,
        }
    }

    pub fn settings_label(&self) -> String {
        let mode = match self.mode {
            Mode::Shared => "Один телефон",
            Mode::Lan => "Рядом",
            Mode::Remote => "Удалённо",
        };
        let unit = match self.settings.format {
            Format::Alternating => "на слово",
            Format::Rounds => "на раунд",
        };
        format!("{mode} · {} слов · {} с {unit}", self.words, self.seconds)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct History(Vec<Record>);

impl History {
    pub fn record(&mut self, view: &Snapshot) -> bool {
        let Some(record) = Record::from_snapshot(view) else {
            return false;
        };
        if let Some(index) = self.0.iter().position(|item| item.key == record.key) {
            let previous = &self.0[index];
            if *previous == record
                || previous.phase == Phase::Finished
                || previous.rounds > record.rounds
            {
                return false;
            }
            self.0[index] = record;
        } else {
            let index = self
                .0
                .partition_point(|item| item.played_at > record.played_at);
            self.0.insert(index, record);
        }
        true
    }

    pub fn page_count(&self) -> usize {
        self.0.len().div_ceil(PAGE_SIZE)
    }

    pub fn page(&self, index: usize) -> &[Record] {
        let start = index.saturating_mul(PAGE_SIZE).min(self.0.len());
        &self.0[start..self.0.len().min(start + PAGE_SIZE)]
    }
}
