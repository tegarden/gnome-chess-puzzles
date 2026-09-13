use crate::puzzle::{Color, PuzzleSession};
use adw::{glib, gtk};
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;

struct Request(Arc<AtomicBool>);
impl Drop for Request {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

// The solution analysis survives hiding the panel, retries, and answer playback.
struct AnalysisJob {
    _request: Request,
    receiver: mpsc::Receiver<Result<crate::analysis::Analysis, String>>,
    result: Option<Result<crate::analysis::Analysis, String>>,
}

impl AnalysisJob {
    fn new(position: crate::puzzle::Position) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (tx, receiver) = mpsc::channel();
        let worker_cancelled = cancelled.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::analysis::analyze(position, worker_cancelled));
        });
        Self {
            _request: Request(cancelled),
            receiver,
            result: None,
        }
    }

    fn poll(&mut self) -> Result<Result<crate::analysis::Analysis, String>, mpsc::TryRecvError> {
        if self.result.is_none() {
            self.result = Some(self.receiver.try_recv()?);
        }
        Ok(self.result.as_ref().unwrap().clone())
    }
}

#[derive(Clone)]
pub struct Continuation {
    widget: gtk::Box,
    move_list: crate::move_list::MoveList,
    evaluation: gtk::Label,
    evaluation_stack: gtk::Stack,
    evaluation_bar: Rc<crate::evaluation_bar::EvaluationBar>,
    grid: gtk::Grid,
    request: Rc<RefCell<Option<Request>>>,
    answer: Option<Rc<RefCell<AnalysisJob>>>,
}

impl Continuation {
    pub fn new(move_list: &crate::move_list::MoveList, session: &PuzzleSession) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 6);
        widget.set_margin_top(24);
        widget.set_visible(false);
        widget.append(&gtk::Label::new(Some("Continuation:")));
        let evaluation = gtk::Label::builder().wrap(true).build();
        evaluation.set_tooltip_text(Some(
            "Stockfish estimate: positive favors White, negative favors Black.",
        ));
        let evaluation_bar = Rc::new(crate::evaluation_bar::EvaluationBar::new());
        let evaluation_stack = gtk::Stack::new();
        evaluation_stack.set_vhomogeneous(false);
        evaluation_stack.add_named(&evaluation, Some("status"));
        evaluation_stack.add_named(&evaluation_bar.widget, Some("score"));
        widget.append(&evaluation_stack);
        let grid = gtk::Grid::builder()
            .column_spacing(12)
            .row_spacing(6)
            .hexpand(true)
            .build();
        widget.append(&grid);
        Self {
            widget,
            move_list: move_list.clone(),
            evaluation,
            evaluation_stack,
            evaluation_bar,
            grid,
            request: Rc::new(RefCell::new(None)),
            answer: (!session.answer_position().is_checkmate()).then(|| {
                Rc::new(RefCell::new(AnalysisJob::new(
                    session.answer_position().clone(),
                )))
            }),
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    pub fn hide(&self) {
        self.request.borrow_mut().take();
        self.widget.set_visible(false);
    }

    pub fn update(&self, session: &PuzzleSession) {
        self.hide();
        if !session.continuation_visible() {
            return;
        }
        while let Some(child) = self.grid.first_child() {
            self.grid.remove(&child);
        }
        self.widget.set_visible(true);
        self.evaluation_stack.set_visible_child_name("status");
        self.evaluation.set_label("Analyzing…");
        self.evaluation.set_tooltip_text(Some(
            "Stockfish estimate: positive favors White, negative favors Black.",
        ));
        let cancelled = Arc::new(AtomicBool::new(false));
        self.request.replace(Some(Request(cancelled.clone())));
        let job = if session.progress().terminal_state().is_some() {
            self.answer
                .clone()
                .expect("non-mating solution has precomputed analysis")
        } else {
            Rc::new(RefCell::new(AnalysisJob::new(session.position().clone())))
        };
        let first_number = self.move_list.continuation_number();
        let columns = self.move_list.columns();
        let evaluation_bar = Rc::downgrade(&self.evaluation_bar);
        let evaluation_stack = self.evaluation_stack.downgrade();
        let evaluation = self.evaluation.downgrade();
        let grid = self.grid.downgrade();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            if cancelled.load(Ordering::Relaxed) {
                return glib::ControlFlow::Break;
            }
            let (Some(evaluation), Some(grid)) = (evaluation.upgrade(), grid.upgrade()) else {
                cancelled.store(true, Ordering::Relaxed);
                return glib::ControlFlow::Break;
            };
            match job.borrow_mut().poll() {
                Ok(Ok(result)) => {
                    evaluation.set_label(&result.evaluation);
                    if let (Some(bar), Some(stack)) =
                        (evaluation_bar.upgrade(), evaluation_stack.upgrade())
                    {
                        bar.set_score(result.score, &result.evaluation);
                        stack.set_visible_child_name("score");
                    }
                    let offset =
                        usize::from(result.moves.first().is_some_and(|m| m.0 == Color::Black));
                    for row in 0..(result.moves.len() + offset).div_ceil(2) {
                        let white = (row * 2)
                            .checked_sub(offset)
                            .and_then(|ply| result.moves.get(ply))
                            .map_or("...", |m| m.1.as_str());
                        let black = result
                            .moves
                            .get(row * 2 + 1 - offset)
                            .map_or("", |m| m.1.as_str());
                        columns.attach_row(
                            &grid,
                            row as i32,
                            [&format!("{}.", first_number + row), white, black],
                        );
                    }
                    if result.moves.is_empty() {
                        grid.attach(
                            &gtk::Label::new(Some("No continuation — game over")),
                            0,
                            0,
                            3,
                            1,
                        );
                    }
                }
                Ok(Err(error)) => {
                    evaluation.set_label("Analysis unavailable");
                    evaluation.set_tooltip_text(Some(&error));
                }
                Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(_) => evaluation.set_label("Analysis unavailable"),
            }
            glib::ControlFlow::Break
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puzzle::{ChessMove, Position};
    use std::time::Instant;

    #[test]
    fn completed_analysis_is_reused_and_cancelled_on_drop() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (tx, receiver) = mpsc::channel();
        let mut job = AnalysisJob {
            _request: Request(cancelled.clone()),
            receiver,
            result: None,
        };
        assert!(matches!(job.poll(), Err(mpsc::TryRecvError::Empty)));
        tx.send(Ok(crate::analysis::Analysis {
            score: crate::analysis::Score::Cp(0),
            evaluation: "Draw".into(),
            moves: vec![],
        }))
        .unwrap();
        drop(tx);
        for _ in 0..2 {
            assert_eq!(job.poll().unwrap().unwrap().evaluation, "Draw");
        }
        drop(job);
        assert!(cancelled.load(Ordering::Relaxed));
    }

    fn drain_for(duration: Duration) {
        let until = Instant::now() + duration;
        let context = glib::MainContext::default();
        while Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    #[ignore = "requires GTK display and Stockfish; run with --test-threads=1"]
    fn gtk_results_retry_cancellation_and_destruction() {
        adw::init().unwrap();
        let mut session = PuzzleSession::new(
            Position::from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq - 0 1").unwrap(),
            ChessMove::from_uci("e7e5").unwrap(),
            vec![ChessMove::from_uci("g1f3").unwrap()],
        )
        .unwrap();
        let moves = crate::move_list::MoveList::new(Color::White, session.total_plies());
        let continuation = Continuation::new(&moves, &session);
        assert!(!continuation.widget.is_visible());
        let answer_job = continuation.answer.as_ref().unwrap().clone();
        let answer_cancelled = answer_job.borrow()._request.0.clone();
        moves.show_move(session.setup_move());
        let outcome = session
            .play_user_move(ChessMove::from_uci("b1c3").unwrap())
            .unwrap();
        if let crate::puzzle::MoveOutcome::Incorrect { user_move } = outcome {
            moves.show_incorrect_move(&user_move);
        }
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.set_margin_bottom(18);
        content.append(moves.widget());
        content.append(continuation.widget());
        let window = gtk::Window::builder()
            .title("Continuation verification")
            .default_width(280)
            .child(&content)
            .build();
        window.present();
        continuation.update(&session);
        let deadline = Instant::now() + Duration::from_secs(12);
        while continuation.evaluation.label() == "Analyzing…" && Instant::now() < deadline {
            drain_for(Duration::from_millis(50));
        }
        assert!(
            continuation.evaluation.label().contains("pawns"),
            "{}",
            continuation.evaluation.label()
        );
        let text = |column, row| {
            continuation
                .grid
                .child_at(column, row)
                .unwrap()
                .downcast::<gtk::Label>()
                .unwrap()
                .label()
        };
        assert_eq!(text(0, 0), "2.");
        assert_eq!(text(1, 0), "...");
        assert!(!text(2, 0).is_empty());
        assert_eq!(text(0, 4), "6.");
        assert!(!text(1, 4).is_empty());
        assert!(!text(2, 4).is_empty());
        assert!(continuation.grid.child_at(0, 5).is_none());
        drain_for(Duration::from_millis(100));
        if let Some(path) = std::env::var_os("GCP_TEST_SNAPSHOT") {
            for (suffix, score) in [
                ("positive", crate::analysis::Score::Cp(986)),
                ("negative", crate::analysis::Score::Cp(-986)),
                ("equal", crate::analysis::Score::Cp(0)),
                ("mate", crate::analysis::Score::Mate(3)),
            ] {
                continuation
                    .evaluation_bar
                    .set_score(score, &score.label(Color::White));
                drain_for(Duration::from_millis(100));
                let paintable = gtk::WidgetPaintable::new(Some(&window));
                let snapshot = gtk::Snapshot::new();
                paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
                let node = snapshot.to_node().unwrap();
                window
                    .renderer()
                    .unwrap()
                    .render_texture(&node, None)
                    .save_to_png(
                        std::path::Path::new(&path).with_extension(format!("{suffix}.png")),
                    )
                    .unwrap();
            }
        }
        continuation.update(&session);
        let cancelled = continuation.request.borrow().as_ref().unwrap().0.clone();
        assert!(session.retry());
        continuation.hide();
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!answer_cancelled.load(Ordering::Relaxed));
        assert!(Rc::ptr_eq(
            &answer_job,
            continuation.answer.as_ref().unwrap()
        ));
        drop(answer_job);
        drain_for(Duration::from_millis(200));
        assert!(!continuation.widget.is_visible());
        assert_eq!(continuation.evaluation.label(), "Analyzing…");
        session
            .play_user_move(ChessMove::from_uci("b1c3").unwrap())
            .unwrap();
        continuation.update(&session);
        let cancelled = continuation.request.borrow().as_ref().unwrap().0.clone();
        window.close();
        drop(continuation);
        assert!(answer_cancelled.load(Ordering::Relaxed));
        assert!(cancelled.load(Ordering::Relaxed));
        drain_for(Duration::from_millis(100));
    }
}
