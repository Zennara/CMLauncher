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

fn shoulder(family: Family, right: bool) -> &'static str {
    (match family {
        Family::PlayStation | Family::Steam => ["L1", "R1"],
        Family::Nintendo => ["L", "R"],
        _ => ["LB", "RB"],
    })[usize::from(right)]
}

pub(super) fn bumper(ui: &mut egui::Ui, family: Option<Family>, right: bool) {
    let Some(family) = family else {
        // A mouse press hides the hints. Keep the tab IDs stable for its release.
        ui.skip_ahead_auto_ids(1);
        return;
    };
    let (_, rect) = ui.allocate_space(vec2(48., 36.));
    cap(ui.painter(), rect.center(), shoulder(family, right), false);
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

#[derive(Clone, Copy)]
pub(crate) enum Glyph {
    Back,
    West,
    North,
    Select,
    Start,
    Stick,
    Left,
    Right,
    Symbols,
}

impl Glyph {
    // Center the icon and label as one unit, including on small keyboard keys.
    pub(crate) fn label(
        self,
        ui: &egui::Ui,
        rect: Rect,
        family: Family,
        text: &str,
        color: Color32,
    ) {
        let p = ui.painter();
        let gap = 4.;
        let room = (rect.width() - self.width() - gap - 4.).max(1.);
        let font = FontId::proportional(13.);
        let mut galley = p.layout_no_wrap(text.into(), font, color);
        if galley.size().x > room {
            galley = p.layout_no_wrap(
                text.into(),
                FontId::proportional((13. * room / galley.size().x).max(9.)),
                color,
            );
        }
        let left = rect.center() - vec2((self.width() + gap + galley.size().x) * 0.5, 0.);
        self.paint(p, left + vec2(self.width() * 0.5, 0.), family);
        p.galley(
            left + vec2(self.width() + gap, -galley.size().y * 0.5),
            galley,
            color,
        );
    }

    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Left | Self::Right => 30.,
            Self::Symbols => 26.,
            _ => 20.,
        }
    }

    pub(crate) fn paint(self, p: &Painter, center: Pos2, family: Family) {
        match self {
            Self::Select => account(p, center, family),
            Self::Start => start(p, center, family),
            Self::Left | Self::Right => cap(
                p,
                center,
                shoulder(family, matches!(self, Self::Right)),
                false,
            ),
            Self::Symbols => cap(p, center, triggers(family)[0], true),
            Self::Stick => {
                p.circle_stroke(center, 10., Stroke::new(1.2, KEY));
                p.circle_filled(center, 8., KEY);
                lettering(p, center, "R", INK);
            }
            Self::Back | Self::West | Self::North => {
                let (xbox, nintendo, color) = match self {
                    Self::Back => ("B", "A", Color32::from_rgb(248, 129, 119)),
                    Self::West => ("X", "Y", Color32::from_rgb(128, 191, 255)),
                    _ => ("Y", "X", Color32::from_rgb(255, 215, 100)),
                };
                if family == Family::PlayStation {
                    let stroke = Stroke::new(
                        1.8,
                        match self {
                            Self::West => Color32::from_rgb(246, 155, 205),
                            Self::North => Color32::from_rgb(115, 223, 184),
                            _ => color,
                        },
                    );
                    p.circle_filled(center, 10., Color32::from_gray(44));
                    match self {
                        Self::West => {
                            p.rect_stroke(
                                Rect::from_center_size(center, vec2(9., 9.)),
                                0.,
                                stroke,
                                egui::StrokeKind::Middle,
                            );
                        }
                        Self::North => {
                            p.add(egui::Shape::closed_line(
                                vec![
                                    center + vec2(0., -6.),
                                    center + vec2(6., 4.),
                                    center + vec2(-6., 4.),
                                ],
                                stroke,
                            ));
                        }
                        _ => {
                            p.circle_stroke(center, 5.5, stroke);
                        }
                    }
                } else {
                    let (label, fill) = match family {
                        Family::Nintendo => (nintendo, KEY),
                        Family::Xbox | Family::Steam => (xbox, color),
                        _ => (xbox, KEY),
                    };
                    p.circle_filled(center, 10., fill);
                    lettering(p, center, label, INK);
                }
            }
        }
    }
}

pub(super) fn button(
    ui: &mut egui::Ui,
    family: Option<Family>,
    glyph: Glyph,
    label: &str,
    enabled: bool,
    primary: bool,
) -> egui::Response {
    let text = if family.is_some() { "" } else { label };
    let mut button = egui::Button::new(egui::RichText::new(text).color(Color32::WHITE));
    if primary {
        button = button.fill(super::shell::ACCENT);
    }
    if family.is_some() {
        let width = ui
            .painter()
            .layout_no_wrap(label.into(), FontId::proportional(13.), Color32::WHITE)
            .size()
            .x;
        button = button.min_size(vec2(width + glyph.width() + 20., 28.));
    }
    let response = ui.add_enabled(enabled, button);
    if let Some(family) = family {
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
        });
        let color = if response.enabled() {
            Color32::WHITE
        } else {
            Color32::GRAY
        };
        glyph.label(ui, response.rect, family, label, color);
    }
    response
}

fn triggers(family: Family) -> [&'static str; 2] {
    match family {
        Family::PlayStation | Family::Steam => ["L2", "R2"],
        Family::Nintendo => ["ZL", "ZR"],
        _ => ["LT", "RT"],
    }
}

pub(super) fn sidebar(p: &Painter, bounds: Rect, family: Family, scroll: bool, account: bool) {
    let triggers = triggers(family);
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
        Glyph::Back.paint(p, hint(0, 0, "Back"), family);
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
            Glyph::Stick.paint(p, hint(1, 1, "Scroll"), family);
        }
    }
    if rows >= 3 {
        select_button(p, hint(0, 2, "Select"), family);
    }
}
