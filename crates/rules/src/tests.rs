use super::*;

fn game(mode: Mode) -> WordGame {
    let mut game = WordGame::new(mode, Difficulty::Hard, 0);
    for seat in Seat::ALL {
        game.set_player(seat, Profile::new("Игрок", 0), 0);
    }
    game
}

fn send(game: &mut WordGame, seat: Seat, action: Action, now: u64) -> bool {
    let view = game.view(seat, now);
    game.command(
        seat,
        Command {
            id: game.command_floor(seat) + 1,
            match_id: view.match_id,
            turn: view.turn,
            round: view.round,
            action,
        },
        now,
    )
}

#[test]
fn custom_dictionary_limits_settings_and_deals_again_when_all_words_were_used() {
    let words: Vec<_> = ["берлога", "ветер", "груша", "дерево", "ёлка"]
        .map(str::to_owned)
        .into();
    let mut game = game(Mode::Lan).with_dictionary(Some(words.clone()));
    assert!(!send(&mut game, Seat::Host, Action::StartMatch, 0));
    let mut settings = GameSettings::from(Difficulty::Hard);
    settings.format = Format::Rounds;
    settings.set_round_size(5);
    assert!(send(
        &mut game,
        Seat::Host,
        Action::SetSettings(settings),
        0
    ));
    assert!(send(&mut game, Seat::Host, Action::StartMatch, 0));
    for (round, seat) in Seat::ALL.into_iter().enumerate() {
        let now = round as u64 * 100;
        if round > 0 {
            assert!(send(&mut game, seat, Action::NextRound, now));
        }
        assert!(send(&mut game, seat, Action::StartTurn, now));
        let mut drawn = Vec::new();
        for _ in 0..5 {
            let view = game.view(seat, now);
            assert_eq!(view.dictionary_size, Some(5));
            assert!(game.view(seat.other(), now).word.is_none());
            drawn.push(view.word.unwrap());
            assert!(send(&mut game, seat, Action::Guessed, now));
        }
        drawn.sort();
        assert_eq!(drawn, words);
    }
}

#[test]
fn ten_alternating_turns_keep_words_private_and_rematch_flips_starter() {
    let mut game = game(Mode::Shared);
    assert!(send(&mut game, Seat::Host, Action::StartMatch, 0));
    let mut words = std::collections::HashSet::new();
    for turn in 0..TURN_COUNT {
        let player = Seat::ALL[turn % 2];
        let waiting = game.view(player, 100);
        assert_eq!(waiting.active, player);
        assert_eq!(waiting.initials.len(), TURN_COUNT);
        assert!(waiting.word.is_none());
        assert!(!send(&mut game, player.other(), Action::StartTurn, 100));
        assert!(send(&mut game, player, Action::StartTurn, 100));
        assert!(words.insert(game.view(player, 100).word.unwrap()));
        assert!(game.view(player.other(), 100).word.is_none());
        assert!(send(
            &mut game,
            player,
            if player == Seat::Host {
                Action::Guessed
            } else {
                Action::Pass
            },
            200
        ));
        assert!(game.view(player, 200).word.is_none());
    }
    let summary = game.view(Seat::Host, 200);
    assert_eq!(summary.phase, Phase::Finished);
    assert_eq!(summary.passes, [0, 5]);
    assert_eq!(summary.winner, Some(Seat::Host));
    assert!(send(&mut game, Seat::Host, Action::Rematch, 500));
    let rematch = game.view(Seat::Host, 500);
    assert_eq!(rematch.active, Seat::Guest);
    assert_eq!(rematch.match_id, summary.match_id + 1);
    assert_eq!(rematch.passes, [0, 0]);
}

#[test]
fn timed_out_move_cannot_be_replayed_or_turned_into_a_guess() {
    let mut game = game(Mode::Lan);
    assert!(send(&mut game, Seat::Host, Action::StartMatch, 0));
    assert!(send(&mut game, Seat::Host, Action::StartTurn, 1000));
    let late = Command {
        id: 7,
        match_id: 1,
        turn: 0,
        round: 1,
        action: Action::Guessed,
    };
    for _ in 0..2 {
        assert!(!game.command(Seat::Host, late, 31_000));
    }
    let view = game.view(Seat::Guest, 31_000);
    assert_eq!(view.outcomes, [Outcome::TimedOut]);
    assert_eq!(view.passes, [1, 0]);
}

#[test]
fn reconnect_and_voice_agreement_preserve_the_remaining_time() {
    let mut game = game(Mode::Remote);
    assert!(!send(&mut game, Seat::Host, Action::StartMatch, 0));
    for seat in Seat::ALL {
        assert!(send(&mut game, seat, Action::Voice(VoiceState::Live), 0));
    }
    assert!(send(&mut game, Seat::Host, Action::StartMatch, 0));
    assert!(send(&mut game, Seat::Host, Action::StartTurn, 1000));
    game.connected(Seat::Guest, false, 6000);
    assert_eq!(game.view(Seat::Host, 6000).remaining_ms, 25_000);
    assert_eq!(game.phase(), Phase::Paused);
    assert!(game.view(Seat::Host, 6000).word.is_none());

    game.connected(Seat::Guest, true, 12_000);
    assert!(!send(&mut game, Seat::Host, Action::ResumeTurn, 12_000));
    assert!(send(
        &mut game,
        Seat::Host,
        Action::ExternalVoice(true),
        12_000
    ));
    assert!(!send(&mut game, Seat::Host, Action::ResumeTurn, 12_000));
    assert!(send(
        &mut game,
        Seat::Guest,
        Action::ExternalVoice(true),
        13_000
    ));
    assert!(send(&mut game, Seat::Host, Action::ResumeTurn, 13_000));
    let view = game.view(Seat::Host, 14_000);
    assert_eq!(view.remaining_ms, 24_000);
    assert_eq!(view.passes, [0, 0]);
    assert!(view.word.is_some());

    game.connected(Seat::Guest, false, 15_000);
    assert!(game.tick(15_000 + RECONNECT_MS));
    assert_eq!(game.phase(), Phase::Interrupted);
}

#[test]
fn round_keeps_one_explainer_and_one_clock_until_the_results() {
    let mut settings = GameSettings::default();
    settings.format = Format::Rounds;
    settings.set_round_size(5);
    let mut game = WordGame::new(Mode::Shared, settings, 0).with_identity("room".into());
    for seat in Seat::ALL {
        game.set_player(seat, Profile::new("", 0), 0);
    }
    let epoch = 1_785_000_000_000;
    assert!(send(&mut game, Seat::Host, Action::StartMatch, epoch));
    let ready = game.view(Seat::Host, epoch);
    assert_eq!(ready.initials.len(), 5);
    assert_eq!(ready.round, 1);
    assert_eq!(ready.played_at, epoch / 1000);
    assert!(send(&mut game, Seat::Host, Action::StartTurn, epoch));
    for offset in 1..=4 {
        let now = epoch + offset * 1000;
        assert!(game.view(Seat::Guest, now).word.is_none());
        assert!(send(&mut game, Seat::Host, Action::Guessed, now));
        let live = game.view(Seat::Host, now);
        assert_eq!(live.active, Seat::Host);
        assert_eq!(live.phase, Phase::Playing);
        assert_eq!(live.remaining_ms, 90_000 - offset * 1000);
        assert!(live.word.is_some());
    }
    assert!(send(&mut game, Seat::Host, Action::Pass, epoch + 5_000));
    let result = game.view(Seat::Guest, epoch + 5_000);
    assert_eq!(result.phase, Phase::RoundEnd);
    assert_eq!(result.guesses, [0, 4]);
    assert_eq!(result.passes, [1, 0]);
    assert_eq!(result.round_guesses, 4);
    assert_eq!(result.completed_rounds, 1);
    assert!(result.word.is_none());
    assert!(send(
        &mut game,
        Seat::Guest,
        Action::NextRound,
        epoch + 7_000
    ));
    let next = game.view(Seat::Host, epoch + 7_000);
    assert_eq!(next.active, Seat::Guest);
    assert_eq!(next.round, 2);
    assert_eq!(next.match_key, result.match_key);
    let stale = Command {
        id: game.command_floor(Seat::Guest) + 1,
        match_id: next.match_id,
        turn: 0,
        round: 1,
        action: Action::StartTurn,
    };
    assert!(!game.command(Seat::Guest, stale, epoch + 7_000));
    assert!(send(
        &mut game,
        Seat::Guest,
        Action::StartTurn,
        epoch + 8_000
    ));
    assert!(send(&mut game, Seat::Guest, Action::Guessed, epoch + 9_000));
    assert!(game.tick(epoch + 98_000));
    let timed_out = game.view(Seat::Host, epoch + 98_000);
    assert_eq!(timed_out.phase, Phase::RoundEnd);
    assert_eq!(timed_out.guesses, [1, 4]);
    assert_eq!(timed_out.passes, [1, 0]);
    assert_eq!(timed_out.turn, 1);
    assert!(send(
        &mut game,
        Seat::Host,
        Action::FinishMatch,
        epoch + 99_000
    ));
    let final_result = game.view(Seat::Host, epoch + 99_000);
    assert_eq!(final_result.phase, Phase::Finished);
    assert_eq!(final_result.winner, Some(Seat::Guest));
    assert_eq!(final_result.played_at, epoch / 1000);
}

#[test]
fn rounds_default_to_ten_words_at_each_difficulty() {
    for difficulty in Difficulty::ALL {
        let mut settings = GameSettings::from(difficulty);
        settings.format = Format::Rounds;
        assert_eq!(settings.word_count(), 10);
        assert_eq!(settings.seconds(), difficulty.seconds() * 2);
    }
}
