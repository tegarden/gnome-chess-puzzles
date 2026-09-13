use crate::analysis::Score;
use adw::gtk;
use gtk::prelude::*;
use std::{cell::Cell, rc::Rc};

pub struct EvaluationBar {
    pub widget: gtk::Overlay,
    background: gtk::DrawingArea,
    label: gtk::Label,
    fraction: Rc<Cell<f64>>,
}

impl EvaluationBar {
    pub fn new() -> Self {
        let background = gtk::DrawingArea::builder()
            .content_height(32)
            .hexpand(true)
            .build();
        let label = gtk::Label::builder()
            .margin_start(10)
            .margin_end(10)
            .build();
        let widget = gtk::Overlay::new();
        widget.set_child(Some(&background));
        widget.add_overlay(&label);
        widget.set_measure_overlay(&label, true);
        widget.set_margin_top(4);
        widget.set_margin_bottom(10);
        let fraction = Rc::new(Cell::new(0.5));
        let value = fraction.clone();
        background.set_draw_func(move |_, cr, width, height| {
            let (w, h) = (width as f64, height as f64);
            if w < 2.0 || h < 2.0 {
                return;
            }
            let radius = 7.0_f64.min(h / 2.0).min(w / 2.0);
            let pi = std::f64::consts::PI;
            cr.new_sub_path();
            cr.arc(w - radius, radius, radius - 0.5, -pi / 2.0, 0.0);
            cr.arc(w - radius, h - radius, radius - 0.5, 0.0, pi / 2.0);
            cr.arc(radius, h - radius, radius - 0.5, pi / 2.0, pi);
            cr.arc(radius, radius, radius - 0.5, pi, pi * 1.5);
            cr.close_path();
            let _ = cr.save();
            cr.clip_preserve();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.fill();
            let split = w * value.get();
            cr.rectangle(split, 0.0, w - split, h);
            cr.set_source_rgb(0.06, 0.06, 0.06);
            let _ = cr.fill();
            let _ = cr.restore();
            cr.new_sub_path();
            cr.arc(w - radius, radius, radius - 0.5, -pi / 2.0, 0.0);
            cr.arc(w - radius, h - radius, radius - 0.5, 0.0, pi / 2.0);
            cr.arc(radius, h - radius, radius - 0.5, pi / 2.0, pi);
            cr.arc(radius, radius, radius - 0.5, pi, pi * 1.5);
            cr.close_path();
            cr.set_source_rgba(0.5, 0.5, 0.5, 0.5);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            cr.set_line_width(2.0);
            for fraction in [0.25, 0.5, 0.75] {
                // Align the edges of each two-pixel mark to whole pixels so
                // antialiasing does not give the marks different intensities.
                let x = (w * fraction).round();
                cr.move_to(x, 0.5);
                cr.line_to(x, h - 0.5);
            }
            let _ = cr.stroke();
        });
        Self {
            widget,
            background,
            label,
            fraction,
        }
    }

    pub fn set_score(&self, score: Score, description: &str) {
        let fraction = score.white_fraction();
        self.fraction.set(fraction);
        let black_leads = fraction < 0.5;
        self.label.set_halign(if black_leads {
            gtk::Align::End
        } else {
            gtk::Align::Start
        });
        let color = if black_leads { "white" } else { "black" };
        self.label.set_markup(&format!(
            "<span foreground=\"{color}\" alpha=\"65535\" weight=\"800\">{}</span>",
            score.compact_label()
        ));
        self.widget.set_tooltip_text(Some(description));
        self.label.set_tooltip_text(Some(description));
        self.background.queue_draw();
    }
}
