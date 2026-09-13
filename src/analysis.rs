//! Bounded, cancellable Stockfish UCI analysis, independent of GTK.
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use crate::puzzle::{ChessMove, Color, Position};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Score {
    Cp(i32),
    Mate(i32),
}

impl Score {
    fn for_white(self, turn: Color) -> Self {
        let sign = if turn == Color::White { 1 } else { -1 };
        match self {
            Self::Cp(cp) => Self::Cp(cp * sign),
            Self::Mate(moves) => Self::Mate(moves * sign),
        }
    }

    pub fn compact_label(self) -> String {
        match self {
            Self::Cp(cp) => format!("{:+.2}", cp as f64 / 100.0),
            Self::Mate(moves) => format!("{}M{}", if moves > 0 { "+" } else { "−" }, moves.abs()),
        }
    }

    pub fn white_fraction(self) -> f64 {
        let split = match self {
            Self::Cp(cp) => (cp as f64 / 100.0).clamp(-9.5, 9.5),
            Self::Mate(moves) => {
                if moves > 0 {
                    (10.0 - 0.1 * moves as f64).max(9.5)
                } else {
                    (-10.0 + 0.1 * (moves as f64).abs()).min(-9.5)
                }
            }
        };
        // Map the split on the [-10, 10] axis to the white share of the bar.
        (split + 10.0) / 20.0
    }

    pub fn label(&self, turn: Color) -> String {
        let sign = if turn == Color::White { 1 } else { -1 };
        match self {
            Self::Cp(cp) => format!("{:+.2} pawns", (*cp as f64) * sign as f64 / 100.0),
            Self::Mate(moves) => {
                let winner = if moves * sign > 0 { "White" } else { "Black" };
                format!("{winner} mates in {}", moves.abs())
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Analysis {
    pub evaluation: String,
    pub score: Score,
    pub moves: Vec<(Color, String)>,
}

#[derive(Debug, PartialEq)]
struct Info {
    score: Score,
    pv: Vec<String>,
}

fn parse_info(line: &str) -> Option<Info> {
    let words: Vec<_> = line.split_whitespace().collect();
    if words.first() != Some(&"info")
        || words.contains(&"string")
        || words.contains(&"lowerbound")
        || words.contains(&"upperbound")
    {
        return None;
    }
    if let Some(i) = words.iter().position(|w| *w == "multipv")
        && words.get(i + 1) != Some(&"1")
    {
        return None;
    }
    let i = words.iter().position(|w| *w == "score")?;
    let value = words.get(i + 2)?.parse().ok()?;
    let score = match *words.get(i + 1)? {
        "cp" => Score::Cp(value),
        "mate" => Score::Mate(value),
        _ => return None,
    };
    let pv = words.iter().position(|w| *w == "pv")?;
    let pv: Vec<_> = words[pv + 1..].iter().map(|s| s.to_string()).collect();
    if pv.is_empty() {
        return None;
    }
    Some(Info { score, pv })
}

// Resolve relative to the executable, so launching from another directory works.
fn adjacent_engine(application: &std::path::Path) -> Option<std::path::PathBuf> {
    let engine = application.parent()?.join("stockfish");
    engine.is_file().then_some(engine)
}

struct Engine {
    child: Child,
    input: ChildStdin,
    lines: mpsc::Receiver<String>,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Also terminates the stdout reader on errors, cancellation, or timeout.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Engine {
    fn start(cancelled: Arc<AtomicBool>) -> Result<Self, String> {
        let executable = std::env::var_os("GCP_STOCKFISH").unwrap_or_else(|| {
            if let Some(bundled) = std::env::current_exe()
                .ok()
                .and_then(|app| adjacent_engine(&app))
            {
                bundled.into_os_string()
            } else if std::path::Path::new("/app/bin/stockfish").exists() {
                "/app/bin/stockfish".into()
            } else if std::path::Path::new("/usr/games/stockfish").exists() {
                "/usr/games/stockfish".into()
            } else {
                "stockfish".into()
            }
        });
        Self::start_command(Command::new(executable), cancelled)
    }

    fn start_command(mut command: Command, cancelled: Arc<AtomicBool>) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start Stockfish: {e}. Place stockfish beside the application, install it on PATH, or set GCP_STOCKFISH."))?;
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut engine = Self {
            child,
            input,
            lines,
            cancelled,
            deadline: Instant::now() + Duration::from_secs(10),
        };
        engine.send("uci")?;
        engine.until("uciok")?;
        engine.send("setoption name Threads value 1\nsetoption name Hash value 32\nsetoption name MultiPV value 1\nisready")?;
        engine.until("readyok")?;
        Ok(engine)
    }

    fn send(&mut self, command: &str) -> Result<(), String> {
        writeln!(self.input, "{command}")
            .and_then(|_| self.input.flush())
            .map_err(|e| e.to_string())
    }

    fn line(&self) -> Result<String, String> {
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err("Analysis cancelled".into());
            }
            if Instant::now() >= self.deadline {
                return Err("Stockfish analysis timed out".into());
            }
            match self.lines.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => return Ok(line),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(_) => return Err("Stockfish exited before completing analysis".into()),
            }
        }
    }

    fn until(&self, marker: &str) -> Result<(), String> {
        while self.line()?.trim() != marker {}
        Ok(())
    }

    fn search(&mut self, position: &Position) -> Result<Info, String> {
        self.send(&format!(
            "position fen {}\ngo movetime 1000",
            position.fen()
        ))?;
        let mut info = None;
        loop {
            let line = self.line()?;
            if line.starts_with("bestmove ") {
                break;
            }
            if let Some(next) = parse_info(&line) {
                info = Some(next);
            }
        }
        info.ok_or_else(|| "Stockfish returned no evaluation or continuation".into())
    }
}

pub fn analyze(mut position: Position, cancelled: Arc<AtomicBool>) -> Result<Analysis, String> {
    if position.is_game_over() {
        return Ok(Analysis {
            score: if position.is_checkmate() {
                Score::Mate(-1).for_white(position.side_to_move())
            } else {
                Score::Cp(0)
            },
            evaluation: if position.is_checkmate() {
                format!(
                    "{} wins by checkmate",
                    if position.side_to_move() == Color::White {
                        "Black"
                    } else {
                        "White"
                    }
                )
            } else {
                "0.00 pawns · Draw".into()
            },
            moves: vec![],
        });
    }
    let mut engine = Engine::start(cancelled)?;
    let info = engine.search(&position)?;
    let evaluation = info.score.label(position.side_to_move());
    let score = info.score.for_white(position.side_to_move());
    let max_plies = if position.side_to_move() == Color::Black {
        9
    } else {
        10
    };
    let mut pv = info.pv.into_iter();
    let mut moves = Vec::new();
    while moves.len() < max_plies && !position.is_game_over() {
        let uci = match pv.next() {
            Some(uci) => uci,
            None => {
                pv = engine.search(&position)?.pv.into_iter();
                continue;
            }
        };
        let chess_move = ChessMove::from_uci(&uci).map_err(|e| e.to_string())?;
        let san = position.algebraic(chess_move).map_err(|e| e.to_string())?;
        moves.push((position.side_to_move(), san));
        position.apply_move(chess_move).map_err(|e| e.to_string())?;
    }
    Ok(Analysis {
        evaluation,
        score,
        moves,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_fraction_is_linear_and_caps_numeric_scores() {
        for (cp, expected) in [
            (i32::MIN, 0.025),
            (-950, 0.025),
            (-500, 0.25),
            (0, 0.5),
            (500, 0.75),
            (950, 0.975),
            (i32::MAX, 0.975),
        ] {
            assert!((Score::Cp(cp).white_fraction() - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn bar_fraction_places_mates_at_the_ends_by_distance() {
        for (moves, expected) in [
            (0, 0.0),
            (-1, 0.005),
            (-2, 0.01),
            (-5, 0.025),
            (-20, 0.025),
            (1, 0.995),
            (2, 0.99),
            (5, 0.975),
            (20, 0.975),
        ] {
            assert!((Score::Mate(moves).white_fraction() - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn parses_only_complete_principal_variations() {
        assert_eq!(
            parse_info("info depth 18 multipv 1 score cp -145 nodes 120 pv e7e5 g1f3"),
            Some(Info {
                score: Score::Cp(-145),
                pv: vec!["e7e5".into(), "g1f3".into()]
            })
        );
        for line in [
            "info string score cp 1 pv a1a2",
            "info score cp 20 lowerbound pv e2e4",
            "info multipv 2 score cp 5 pv d2d4",
            "info score cp 4",
            "bestmove e2e4",
        ] {
            assert!(parse_info(line).is_none());
        }
        assert_eq!(
            parse_info("info score mate -2 pv e7e5").unwrap().score,
            Score::Mate(-2)
        );
    }
    #[test]
    fn scores_use_white_perspective() {
        assert_eq!(Score::Cp(-145).label(Color::Black), "+1.45 pawns");
        assert_eq!(Score::Cp(-145).label(Color::White), "-1.45 pawns");
        assert_eq!(Score::Mate(3).label(Color::Black), "Black mates in 3");
        assert_eq!(Score::Mate(-2).label(Color::Black), "White mates in 2");
    }
    #[test]
    #[ignore = "requires Stockfish (GCP_STOCKFISH or PATH)"]
    fn real_engine_returns_five_move_rows() {
        for (turn, expected_count, first_color) in [("w", 10, Color::White), ("b", 9, Color::Black)]
        {
            let position = Position::from_fen(&format!(
                "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR {turn} KQkq - 0 1"
            ))
            .unwrap();
            let result = analyze(position, Arc::new(AtomicBool::new(false))).unwrap();
            assert_eq!(result.moves.len(), expected_count);
            assert_eq!(result.moves[0].0, first_color);
            assert_eq!(result.moves.last().unwrap().0, Color::Black);
        }
    }
    fn fake_engine(script: &str) -> Engine {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        Engine::start_command(command, Arc::new(AtomicBool::new(false))).unwrap()
    }

    const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

    #[test]
    fn uci_handshake_and_search_keep_last_exact_score() {
        let mut engine = fake_engine(
            r#"
            while read -r line; do
                case "$line" in
                    uci) echo uciok ;;
                    isready) echo readyok ;;
                    go*)
                        echo 'info depth 1 score cp 1 pv e2e4'
                        echo 'info depth 2 score cp 20 pv d2d4 d7d5'
                        echo 'info depth 3 score cp 30 lowerbound pv e2e4'
                        echo 'bestmove d2d4' ;;
                esac
            done
        "#,
        );
        let info = engine.search(&Position::from_fen(START).unwrap()).unwrap();
        assert_eq!(info.score, Score::Cp(20));
        assert_eq!(info.pv, vec!["d2d4", "d7d5"]);
    }

    #[test]
    fn stalled_engine_times_out_and_cancellation_interrupts_read() {
        let mut engine = fake_engine(
            r#"
            while read -r line; do
                case "$line" in uci) echo uciok ;; isready) echo readyok ;; esac
            done
        "#,
        );
        engine.deadline = Instant::now() + Duration::from_millis(100);
        assert!(
            engine
                .search(&Position::from_fen(START).unwrap())
                .unwrap_err()
                .contains("timed out")
        );
        engine.cancelled.store(true, Ordering::Relaxed);
        assert!(engine.line().unwrap_err().contains("cancelled"));
    }

    #[test]
    fn engine_exit_is_reported() {
        let mut engine = fake_engine(
            r#"
            while read -r line; do
                case "$line" in uci) echo uciok ;; isready) echo readyok ;; go*) exit 0 ;; esac
            done
        "#,
        );
        assert!(
            engine
                .search(&Position::from_fen(START).unwrap())
                .unwrap_err()
                .contains("exited")
        );
    }

    #[test]
    fn stalemate_needs_no_engine_and_has_no_moves() {
        let position = Position::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1").unwrap();
        let result = analyze(position, Arc::new(AtomicBool::new(false))).unwrap();
        assert!(result.evaluation.contains("Draw"));
        assert!(result.moves.is_empty());
    }

    #[test]
    #[ignore = "requires Stockfish (GCP_STOCKFISH or PATH)"]
    fn real_engine_shortens_mating_lines() {
        let position = Position::from_fen("7k/8/5KQ1/8/8/8/8/8 w - - 0 1").unwrap();
        let result = analyze(position, Arc::new(AtomicBool::new(false))).unwrap();
        assert_eq!(result.evaluation, "White mates in 1");
        assert_eq!(result.moves.len(), 1);
        assert!(result.moves[0].1.ends_with('#'));
    }
}
