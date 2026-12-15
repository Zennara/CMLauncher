//! Controller hints are paint only. They never enter the focus order.
use crate::controller::Family;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Stroke};

const KEY: Color32 = Color32::from_gray(224);
const INK: Color32 = Color32::from_gray(27);
const LABEL: Color32 = Color32::from_gray(195);

fn lettering(p: &Painter, center: Pos2, label: &str, color: Color32) {
    p.text(
        center,
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.),
        color,
    );
}

fn cap(p: &Painter, center: Pos2, label: &str, trigger: bool) {
    let size = if trigger {
        vec2(26., 21.)
    } else {
        vec2(30., 18.)
    };
    let rounding = if trigger {
        egui::CornerRadius {
            nw: 9,
            ne: 9,
            sw: 4,
            se: 4,
        }
    } else {
        egui::CornerRadius::same(5)
    };
    p.rect_filled(Rect::from_center_size(center, size), rounding, KEY);
    lettering(p, center, label, INK);
}

pub(super) fn bumper(ui: &mut egui::Ui, family: Option<Family>, right: bool) {
    let Some(family) = family else {
        // A mouse press hides the hints. Keep the tab IDs stable for its release.
        ui.skip_ahead_auto_ids(1);
        return;
    };
    let (_, rect) = ui.allocate_space(vec2(48., 36.));
    let labels = match family {
        Family::PlayStation | Family::Steam => ["L1", "R1"],
        Family::Nintendo => ["L", "R"],
        _ => ["LB", "RB"],
    };
    cap(
        ui.painter(),
        rect.center(),
        labels[usize::from(right)],
        false,
    );
}

pub(super) fn account(p: &Painter, center: Pos2, family: Family) {
    let stroke = Stroke::new(1.5, KEY);
    match family {
        Family::Nintendo => {
            p.line_segment([center - vec2(6., 0.), center + vec2(6., 0.)], stroke);
        }
        Family::PlayStation => {
            // Share / Create
            for dx in [-1., 0., 1.] {
                p.line_segment(
                    [center + vec2(dx * 3., 4.), center + vec2(dx * 7., -5.)],
                    stroke,
                );
            }
        }
        _ => {
            // View / Select
            let rear = Rect::from_center_size(center - vec2(3., 2.5), vec2(11., 9.));
            let front = Rect::from_center_size(center + vec2(3., 2.5), rear.size());
            p.line_segment([rear.left_top(), rear.right_top()], stroke);
            p.line_segment([rear.left_top(), rear.left_bottom()], stroke);
            p.line_segment([rear.right_top(), rear.right_top() + vec2(0., 2.)], stroke);
            p.line_segment(
                [rear.left_bottom(), rear.left_bottom() + vec2(3., 0.)],
                stroke,
            );
            p.rect_stroke(front, 0., stroke, egui::StrokeKind::Middle);
        }
    }
}

pub(super) fn start(p: &Painter, center: Pos2, family: Family) {
    let stroke = Stroke::new(1.5, Color32::WHITE);
    let line = |a, b| {
        p.line_segment([center + a, center + b], stroke);
    };
    match family {
        Family::Nintendo => {
            line(vec2(-6., 0.), vec2(6., 0.));
            line(vec2(0., -6.), vec2(0., 6.));
        }
        Family::PlayStation => {
            for dx in [-1., 0., 1.] {
                line(vec2(dx * 3., 0.), vec2(dx * 6., -6.));
            }
            p.rect_stroke(
                Rect::from_center_size(center + vec2(0., 5.), vec2(14., 5.)),
                3.,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        _ => {
            p.circle_stroke(center, 9., stroke);
            for y in [-3., 0., 3.] {
                line(vec2(-4.5, y), vec2(4.5, y));
            }
        }
    }
}

fn select_button(p: &Painter, center: Pos2, family: Family) {
    if family == Family::PlayStation {
        p.circle_filled(center, 10., Color32::from_gray(52));
        for y in [-4., 4.] {
            p.line_segment(
                [center - vec2(4., y), center + vec2(4., y)],
                Stroke::new(2., Color32::from_rgb(128, 191, 255)),
            );
        }
    } else {
        let color = match family {
            Family::Xbox | Family::Steam => Color32::from_rgb(137, 213, 112),
            _ => KEY,
        };
        p.circle_filled(center, 10., color);
        let label = if family == Family::Nintendo { "B" } else { "A" };
        lettering(p, center, label, INK);
    }
}

pub(super) fn sidebar(p: &Painter, bounds: Rect, family: Family, scroll: bool, account: bool) {
    let triggers = match family {
        Family::PlayStation | Family::Steam => ["L2", "R2"],
        Family::Nintendo => ["ZL", "ZR"],
        _ => ["LT", "RT"],
    };
    // Yield rows to status messages and download progress on small windows.
    let rows = ((bounds.height() - 6.) / 28.).floor().clamp(0., 3.) as usize;
    if rows == 0 {
        return;
    }
    let step = (bounds.height() / rows as f32).min(33.);
    let first_y = bounds.center().y - (rows - 1) as f32 * step / 2.;
    let hint = |col: usize, row: usize, label: &str| {
        let c = pos2(
            bounds.left() + 28. + 88. * col as f32,
            first_y + row as f32 * step,
        );
        p.text(
            c + vec2(19., 0.),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.),
            LABEL,
        );
        c
    };
    if account {
        let center = hint(0, 0, "Back");
        if family == Family::PlayStation {
            p.circle_filled(center, 10., Color32::from_gray(52));
            p.circle_stroke(
                center,
                5.5,
                Stroke::new(2., Color32::from_rgb(255, 130, 130)),
            );
        } else {
            let (label, color) = match family {
                Family::Nintendo => ("A", KEY),
                Family::Xbox | Family::Steam => ("B", Color32::from_rgb(248, 129, 119)),
                _ => ("B", KEY),
            };
            p.circle_filled(center, 10., color);
            lettering(p, center, label, INK);
        }
    } else {
        cap(p, hint(0, 0, "Up"), triggers[0], true);
        cap(p, hint(1, 0, "Down"), triggers[1], true);
    }
    if rows >= 2 {
        let c = hint(0, 1, "Move");
        for size in [vec2(20., 7.), vec2(7., 20.)] {
            p.rect_filled(Rect::from_center_size(c, size), 1.5, KEY);
        }
        p.circle_filled(c, 1.9, INK);
        if scroll {
            let c = hint(1, 1, "Scroll");
            p.circle_stroke(c, 10., Stroke::new(1.2, KEY));
            p.circle_filled(c, 8., KEY);
            lettering(p, c, "R", INK);
        }
    }
    if rows >= 3 {
        select_button(p, hint(0, 2, "Select"), family);
    }
}
