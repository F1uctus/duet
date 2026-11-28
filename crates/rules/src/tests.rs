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
            action,
        },
        now,
    )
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
