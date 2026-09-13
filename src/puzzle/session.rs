use std::fmt;

use super::{ChessMove, Position};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalState {
    Succeeded,
    SucceededAfterRetry,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    InProgress,
    Incorrect,
    Complete(TerminalState),
}

impl Progress {
    pub fn feedback_text(self) -> &'static str {
        match self {
            Self::Incorrect => "That move is not correct.",
            Self::Complete(TerminalState::Succeeded | TerminalState::SucceededAfterRetry) => {
                "You solved the puzzle."
            }
            Self::InProgress | Self::Complete(TerminalState::Failed) => "",
        }
    }

    pub fn retry_enabled(self) -> bool {
        self == Self::Incorrect
    }

    pub fn show_answer_enabled(self) -> bool {
        matches!(self, Self::InProgress | Self::Incorrect)
    }

    pub fn terminal_state(self) -> Option<TerminalState> {
        match self {
            Self::Complete(terminal_state) => Some(terminal_state),
            Self::InProgress | Self::Incorrect => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MoveOutcome {
    Incorrect {
        user_move: NotatedMove,
    },
    Correct {
        user_move: NotatedMove,
        opponent_move: Option<NotatedMove>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotatedMove {
    pub chess_move: ChessMove,
    pub color: super::Color,
    pub algebraic: String,
    pub ply: usize,
}

#[derive(Clone, Debug)]
pub struct AnswerStep {
    pub played_move: NotatedMove,
    pub position: Position,
}

pub struct PuzzleSession {
    position: Position,
    answer_position: Position,
    solution: Vec<ChessMove>,
    next_move: usize,
    made_mistake: bool,
    progress: Progress,
    retry_position: Option<Position>,
    last_opponent_move: ChessMove,
    setup_move: NotatedMove,
}

impl PuzzleSession {
    pub fn new(
        mut initial_position: Position,
        setup_move: ChessMove,
        solution: Vec<ChessMove>,
    ) -> Result<Self, SessionError> {
        if solution.is_empty() || solution.len() % 2 == 0 {
            return Err(SessionError(
                "a puzzle solution must contain an odd number of moves".into(),
            ));
        }
        let setup_move = NotatedMove {
            chess_move: setup_move,
            color: initial_position.side_to_move(),
            algebraic: initial_position
                .algebraic(setup_move)
                .map_err(|error| SessionError(format!("could not format setup move: {error}")))?,
            ply: 0,
        };
        initial_position
            .apply_move(setup_move.chess_move)
            .map_err(|error| SessionError(format!("could not apply setup move: {error}")))?;

        let mut answer_position = initial_position.clone();
        for chess_move in &solution {
            answer_position
                .apply_move(*chess_move)
                .map_err(|error| SessionError(format!("could not apply solution move: {error}")))?;
        }

        Ok(Self {
            answer_position,
            position: initial_position,
            solution,
            next_move: 0,
            made_mistake: false,
            progress: Progress::InProgress,
            retry_position: None,
            last_opponent_move: setup_move.chess_move,
            setup_move,
        })
    }

    pub fn position(&self) -> &Position {
        &self.position
    }

    pub fn answer_position(&self) -> &Position {
        &self.answer_position
    }

    pub fn progress(&self) -> Progress {
        self.progress
    }

    pub fn incorrect_move_hint(&self) -> Option<super::Square> {
        (self.progress == Progress::Incorrect)
            .then(|| {
                self.solution
                    .get(self.next_move)
                    .map(|chess_move| chess_move.from)
            })
            .flatten()
    }

    pub fn continuation_visible(&self) -> bool {
        self.progress == Progress::Incorrect
            || (self.progress.terminal_state().is_some() && !self.position.is_checkmate())
    }

    pub fn last_opponent_move(&self) -> ChessMove {
        self.last_opponent_move
    }

    pub fn setup_move(&self) -> &NotatedMove {
        &self.setup_move
    }

    pub fn total_plies(&self) -> usize {
        self.solution.len() + 1
    }

    pub fn play_user_move(&mut self, user_move: ChessMove) -> Result<MoveOutcome, SessionError> {
        if self.progress != Progress::InProgress {
            return Err(SessionError(
                "the puzzle is not accepting a user move".into(),
            ));
        }

        let position_before_move = self.position.clone();
        let user_move = NotatedMove {
            chess_move: user_move,
            color: self.position.side_to_move(),
            algebraic: self
                .position
                .algebraic(user_move)
                .map_err(|error| SessionError(format!("could not format user move: {error}")))?,
            ply: self.next_move + 1,
        };
        self.position
            .apply_move(user_move.chess_move)
            .map_err(|error| SessionError(format!("could not apply user move: {error}")))?;

        let matches_solution = self.solution.get(self.next_move) == Some(&user_move.chess_move);
        let is_checkmate = self.position.is_checkmate();
        if !matches_solution && !is_checkmate {
            self.made_mistake = true;
            self.progress = Progress::Incorrect;
            self.retry_position = Some(position_before_move);
            return Ok(MoveOutcome::Incorrect { user_move });
        }

        if is_checkmate {
            self.next_move = self.solution.len();
            self.complete_successfully();
            return Ok(MoveOutcome::Correct {
                user_move,
                opponent_move: None,
            });
        }

        self.next_move += 1;
        if self.next_move == self.solution.len() {
            self.complete_successfully();
            return Ok(MoveOutcome::Correct {
                user_move,
                opponent_move: None,
            });
        }

        let opponent_chess_move = self.solution[self.next_move];
        let opponent_move = NotatedMove {
            chess_move: opponent_chess_move,
            color: self.position.side_to_move(),
            algebraic: self
                .position
                .algebraic(opponent_chess_move)
                .map_err(|error| {
                    SessionError(format!("could not format opponent move: {error}"))
                })?,
            ply: self.next_move + 1,
        };
        self.position
            .apply_move(opponent_move.chess_move)
            .map_err(|error| SessionError(format!("could not apply opponent move: {error}")))?;
        self.next_move += 1;
        self.last_opponent_move = opponent_move.chess_move;

        Ok(MoveOutcome::Correct {
            user_move,
            opponent_move: Some(opponent_move),
        })
    }

    fn complete_successfully(&mut self) {
        self.progress = Progress::Complete(if self.made_mistake {
            TerminalState::SucceededAfterRetry
        } else {
            TerminalState::Succeeded
        });
    }

    pub fn retry(&mut self) -> bool {
        if self.progress != Progress::Incorrect {
            return false;
        }

        let Some(position) = self.retry_position.take() else {
            return false;
        };
        self.position = position;
        self.progress = Progress::InProgress;
        true
    }

    pub fn show_answer(&mut self) -> Result<Vec<AnswerStep>, SessionError> {
        if !matches!(self.progress, Progress::InProgress | Progress::Incorrect) {
            return Err(SessionError("the puzzle is already complete".into()));
        }

        let mut answer_position = if self.progress == Progress::Incorrect {
            self.retry_position
                .clone()
                .ok_or_else(|| SessionError("the retry position is unavailable".into()))?
        } else {
            self.position.clone()
        };
        let remaining_moves = &self.solution[self.next_move..];
        if remaining_moves.is_empty() {
            return Err(SessionError(
                "the puzzle has no remaining answer moves".into(),
            ));
        }

        let mut steps = Vec::with_capacity(remaining_moves.len());
        for answer_move in remaining_moves {
            let played_move = NotatedMove {
                chess_move: *answer_move,
                color: answer_position.side_to_move(),
                algebraic: answer_position.algebraic(*answer_move).map_err(|error| {
                    SessionError(format!("could not format answer move: {error}"))
                })?,
                ply: steps.len() + self.next_move + 1,
            };
            answer_position
                .apply_move(*answer_move)
                .map_err(|error| SessionError(format!("could not apply answer move: {error}")))?;
            steps.push(AnswerStep {
                played_move,
                position: answer_position.clone(),
            });
        }

        self.position = answer_position;
        self.next_move = self.solution.len();
        self.progress = Progress::Complete(TerminalState::Failed);
        self.retry_position = None;
        Ok(steps)
    }
}

#[derive(Debug)]
pub struct SessionError(String);

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puzzle::{Color, Piece, Role};

    const STARTING_POSITION_BLACK_TO_MOVE: &str =
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq - 0 1";

    fn session(solution: &[&str]) -> PuzzleSession {
        PuzzleSession::new(
            Position::from_fen(STARTING_POSITION_BLACK_TO_MOVE).unwrap(),
            ChessMove::from_uci("e7e5").unwrap(),
            solution
                .iter()
                .map(|value| ChessMove::from_uci(value).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn incorrect_hint_marks_expected_origin_and_clears_on_retry_or_answer() {
        let expected = ChessMove::from_uci("g1f3").unwrap();
        for wrong in ["b1c3", "g1h3"] {
            let mut session = session(&["g1f3"]);
            assert_eq!(session.incorrect_move_hint(), None);
            session
                .play_user_move(ChessMove::from_uci(wrong).unwrap())
                .unwrap();
            assert_eq!(session.incorrect_move_hint(), Some(expected.from));
            assert!(session.retry());
            assert_eq!(session.incorrect_move_hint(), None);
            session
                .play_user_move(ChessMove::from_uci(wrong).unwrap())
                .unwrap();
            session.show_answer().unwrap();
            assert_eq!(session.incorrect_move_hint(), None);
        }
    }

    #[test]
    fn correct_moves_apply_the_opponent_reply_and_complete_the_puzzle() {
        let mut session = session(&["g1f3", "b8c6", "d2d4"]);
        let answer = session.answer_position().fen();

        let outcome = session
            .play_user_move(ChessMove::from_uci("g1f3").unwrap())
            .unwrap();
        let MoveOutcome::Correct {
            user_move,
            opponent_move: Some(opponent_move),
        } = outcome
        else {
            panic!("expected a correct move with an opponent reply");
        };
        assert_eq!(user_move.algebraic, "Nf3");
        assert_eq!(opponent_move.algebraic, "Nc6");
        assert_eq!(session.progress(), Progress::InProgress);
        assert_eq!(
            session.position().piece_at(2, 5),
            Some(Piece {
                color: Color::Black,
                role: Role::Knight,
            })
        );

        session
            .play_user_move(ChessMove::from_uci("d2d4").unwrap())
            .unwrap();
        assert_eq!(
            session.progress(),
            Progress::Complete(TerminalState::Succeeded)
        );
        assert_eq!(session.position().fen(), answer);
    }

    #[test]
    fn answer_position_is_ready_before_play_and_survives_retry_and_reveal() {
        let mut puzzle = session(&["g1f3", "b8c6", "d2d4"]);
        let answer = puzzle.answer_position().fen();
        assert_ne!(puzzle.position().fen(), answer);
        puzzle
            .play_user_move(ChessMove::from_uci("g1f3").unwrap())
            .unwrap();
        puzzle
            .play_user_move(ChessMove::from_uci("a2a3").unwrap())
            .unwrap();
        assert_eq!(puzzle.answer_position().fen(), answer);
        assert!(puzzle.retry());
        puzzle.show_answer().unwrap();
        assert_eq!(puzzle.position().fen(), answer);
    }

    #[test]
    fn continuation_appears_on_success_and_is_hidden_in_a_new_session() {
        let mut completed = session(&["g1f3"]);
        completed
            .play_user_move(ChessMove::from_uci("g1f3").unwrap())
            .unwrap();
        assert!(completed.continuation_visible());
        assert!(!session(&["g1f3"]).continuation_visible());
    }

    #[test]
    fn revealed_checkmate_has_no_continuation() {
        let mut session = PuzzleSession::new(
            Position::from_fen("6Qk/p1p3pp/4N3/1p6/2q1r1n1/2B5/PP4PP/3R1R1K b - - 0 28").unwrap(),
            ChessMove::from_uci("h8g8").unwrap(),
            vec![ChessMove::from_uci("f1f8").unwrap()],
        )
        .unwrap();
        session.show_answer().unwrap();
        assert!(session.position().is_checkmate());
        assert!(!session.continuation_visible());
    }

    #[test]
    fn alternate_checkmate_is_accepted_for_puzzle_001kr() {
        let mut session = PuzzleSession::new(
            Position::from_fen("6Qk/p1p3pp/4N3/1p6/2q1r1n1/2B5/PP4PP/3R1R1K b - - 0 28").unwrap(),
            ChessMove::from_uci("h8g8").unwrap(),
            vec![ChessMove::from_uci("f1f8").unwrap()],
        )
        .unwrap();

        let outcome = session
            .play_user_move(ChessMove::from_uci("d1d8").unwrap())
            .unwrap();

        let MoveOutcome::Correct {
            user_move,
            opponent_move: None,
        } = outcome
        else {
            panic!("alternate checkmate should complete the puzzle");
        };
        assert_eq!(user_move.algebraic, "Rd8#");
        assert!(session.position().is_checkmate());
        assert!(!session.continuation_visible());
        assert_eq!(
            session.progress(),
            Progress::Complete(TerminalState::Succeeded)
        );
    }

    #[test]
    fn retry_restores_the_position_but_preserves_the_mistake() {
        let mut session = session(&["g1f3"]);
        let before_mistake = session.position().clone();
        assert!(!session.continuation_visible());

        let outcome = session
            .play_user_move(ChessMove::from_uci("b1c3").unwrap())
            .unwrap();
        assert!(matches!(outcome, MoveOutcome::Incorrect { .. }));
        assert_eq!(session.progress(), Progress::Incorrect);
        assert!(session.continuation_visible());
        assert!(session.retry());
        assert!(!session.continuation_visible());
        assert_eq!(
            session.position().piece_at(1, 0),
            before_mistake.piece_at(1, 0)
        );

        session
            .play_user_move(ChessMove::from_uci("g1f3").unwrap())
            .unwrap();
        assert_eq!(
            session.progress(),
            Progress::Complete(TerminalState::SucceededAfterRetry)
        );
        assert!(session.continuation_visible());
    }

    #[test]
    fn showing_the_answer_fails_and_disables_both_actions() {
        let mut session = session(&["g1f3", "b8c6", "d2d4"]);

        let steps = session.show_answer().unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(
            steps[0].played_move.chess_move,
            ChessMove::from_uci("g1f3").unwrap()
        );
        assert_eq!(steps[0].played_move.algebraic, "Nf3");
        assert_eq!(
            steps[1].played_move.chess_move,
            ChessMove::from_uci("b8c6").unwrap()
        );
        assert_eq!(steps[1].played_move.algebraic, "Nc6");
        assert_eq!(
            steps[2].played_move.chess_move,
            ChessMove::from_uci("d2d4").unwrap()
        );
        assert_eq!(steps[2].played_move.algebraic, "d4");
        assert_eq!(steps[0].position.piece_at(6, 0), None);
        assert_eq!(
            steps[1].position.piece_at(2, 5),
            Some(Piece {
                color: Color::Black,
                role: Role::Knight,
            })
        );

        let progress = session.progress();
        assert_eq!(progress, Progress::Complete(TerminalState::Failed));
        assert!(session.continuation_visible());
        assert_eq!(progress.feedback_text(), "");
        assert!(!progress.retry_enabled());
        assert!(!progress.show_answer_enabled());
        assert_eq!(session.position().piece_at(6, 0), None);
        assert_eq!(
            session.position().piece_at(3, 3),
            Some(Piece {
                color: Color::White,
                role: Role::Pawn,
            })
        );
    }

    #[test]
    fn showing_the_answer_discards_an_incorrect_move_first() {
        let mut session = session(&["g1f3"]);
        session
            .play_user_move(ChessMove::from_uci("b1c3").unwrap())
            .unwrap();

        session.show_answer().unwrap();

        assert_eq!(
            session.position().piece_at(1, 0),
            Some(Piece {
                color: Color::White,
                role: Role::Knight,
            })
        );
        assert_eq!(session.position().piece_at(6, 0), None);
        assert_eq!(
            session.position().piece_at(5, 2),
            Some(Piece {
                color: Color::White,
                role: Role::Knight,
            })
        );
    }

    #[test]
    fn progress_exposes_the_incorrect_move_feedback() {
        assert_eq!(Progress::InProgress.feedback_text(), "");
        assert!(!Progress::InProgress.retry_enabled());
        assert!(Progress::InProgress.show_answer_enabled());
        assert_eq!(Progress::InProgress.terminal_state(), None);

        assert_eq!(
            Progress::Incorrect.feedback_text(),
            "That move is not correct."
        );
        assert!(Progress::Incorrect.retry_enabled());
        assert!(Progress::Incorrect.show_answer_enabled());
        assert_eq!(Progress::Incorrect.terminal_state(), None);

        for terminal_state in [TerminalState::Succeeded, TerminalState::SucceededAfterRetry] {
            let progress = Progress::Complete(terminal_state);
            assert_eq!(progress.feedback_text(), "You solved the puzzle.");
            assert!(!progress.retry_enabled());
            assert!(!progress.show_answer_enabled());
            assert_eq!(progress.terminal_state(), Some(terminal_state));
        }
    }
}
