//! Crisp vector icons drawn with the egui painter (no icon font needed).

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Volume,
    Muted,
    Fullscreen,
    ExitFullscreen,
    Settings,
    Stats,
    Live,
    Tune,
    Search,
    List,
    Heart,
    Subs,
    Download,
    Home,
    User,
    Theater,
    Check,
}

pub fn paint(p: &Painter, r: Rect, icon: Icon, c: Color32) {
    let s = r.width().min(r.height());
    let ctr = r.center();
    let u = s / 24.0; // design grid is 24×24
    let at = |x: f32, y: f32| -> Pos2 { ctr + vec2((x - 12.0) * u, (y - 12.0) * u) };
    let st = Stroke::new(2.0 * u, c);
    match icon {
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![at(7.0, 4.5), at(19.5, 12.0), at(7.0, 19.5)], c, Stroke::NONE));
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_min_max(at(6.0, 5.0), at(10.0, 19.0)), CornerRadius::same(1), c);
            p.rect_filled(Rect::from_min_max(at(14.0, 5.0), at(18.0, 19.0)), CornerRadius::same(1), c);
        }
        Icon::Volume | Icon::Muted => {
            p.add(Shape::convex_polygon(
                vec![at(3.0, 9.0), at(7.0, 9.0), at(12.0, 4.5), at(12.0, 19.5), at(7.0, 15.0), at(3.0, 15.0)],
                c,
                Stroke::NONE,
            ));
            if icon == Icon::Muted {
                p.line_segment([at(15.5, 9.0), at(21.0, 15.0)], st);
                p.line_segment([at(21.0, 9.0), at(15.5, 15.0)], st);
            } else {
                arc(p, at(12.0, 12.0), 4.5 * u, st);
                arc(p, at(12.0, 12.0), 8.5 * u, st);
            }
        }
        Icon::Fullscreen | Icon::ExitFullscreen => {
            let corners = [(4.0, 4.0, 1.0, 1.0), (20.0, 4.0, -1.0, 1.0), (4.0, 20.0, 1.0, -1.0), (20.0, 20.0, -1.0, -1.0)];
            for (x, y, dx, dy) in corners {
                let (x, y) = if icon == Icon::ExitFullscreen { (x + dx * 5.0, y + dy * 5.0) } else { (x, y) };
                let k = if icon == Icon::ExitFullscreen { -1.0 } else { 1.0 };
                p.line_segment([at(x, y), at(x + dx * 5.0 * k, y)], st);
                p.line_segment([at(x, y), at(x, y + dy * 5.0 * k)], st);
            }
        }
        Icon::Settings => {
            p.circle_stroke(ctr, 3.2 * u, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([ctr + d * 6.5 * u, ctr + d * 9.5 * u], Stroke::new(2.6 * u, c));
            }
            p.circle_stroke(ctr, 6.8 * u, st);
        }
        Icon::Stats => {
            for (i, h) in [7.0, 13.0, 10.0, 16.0].iter().enumerate() {
                let x = 4.5 + i as f32 * 4.5;
                p.rect_filled(Rect::from_min_max(at(x, 20.0 - h), at(x + 2.8, 20.0)), CornerRadius::same(1), c);
            }
        }
        Icon::Live => {
            p.circle_filled(ctr, 3.0 * u, c);
            arc(p, ctr, 7.0 * u, st);
            arc_left(p, ctr, 7.0 * u, st);
        }
        Icon::Search => {
            p.circle_stroke(at(10.5, 10.5), 6.0 * u, st);
            p.line_segment([at(15.0, 15.0), at(20.0, 20.0)], Stroke::new(2.4 * u, c));
        }
        Icon::List => {
            for y in [6.0, 12.0, 18.0] {
                p.circle_filled(at(4.5, y), 1.6 * u, c);
                p.line_segment([at(8.5, y), at(20.5, y)], st);
            }
        }
        Icon::Heart => {
            p.circle_filled(at(8.3, 9.2), 4.4 * u, c);
            p.circle_filled(at(15.7, 9.2), 4.4 * u, c);
            p.add(Shape::convex_polygon(vec![at(4.0, 10.8), at(20.0, 10.8), at(12.0, 20.0)], c, Stroke::NONE));
        }
        Icon::Subs => {
            p.rect_stroke(Rect::from_min_max(at(3.0, 6.0), at(21.0, 19.0)), CornerRadius::same((3.0 * u) as u8), st, egui::StrokeKind::Middle);
            p.line_segment([at(6.0, 3.0), at(18.0, 3.0)], st);
            p.add(Shape::convex_polygon(vec![at(10.0, 9.5), at(15.0, 12.5), at(10.0, 15.5)], c, Stroke::NONE));
        }
        Icon::Theater => {
            p.rect_stroke(Rect::from_min_max(at(2.5, 6.0), at(21.5, 18.0)), CornerRadius::same((2.0 * u) as u8), st, egui::StrokeKind::Middle);
        }
        Icon::Check => {
            p.add(Shape::line(vec![at(4.0, 12.5), at(9.5, 18.0), at(20.0, 6.0)], Stroke::new(2.6 * u, c)));
        }
        Icon::User => {
            p.circle_stroke(at(12.0, 8.0), 4.0 * u, st);
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI + std::f32::consts::PI * i as f32 / 12.0;
                    at(12.0, 21.0) + vec2(a.cos(), a.sin()) * 7.5 * u
                })
                .collect();
            p.add(Shape::line(pts, st));
        }
        Icon::Home => {
            p.add(Shape::convex_polygon(vec![at(12.0, 3.0), at(21.0, 11.0), at(3.0, 11.0)], c, Stroke::NONE));
            p.rect_filled(Rect::from_min_max(at(5.5, 10.5), at(18.5, 20.5)), CornerRadius::same(1), c);
        }
        Icon::Download => {
            p.line_segment([at(12.0, 3.0), at(12.0, 15.0)], st);
            p.line_segment([at(7.0, 10.5), at(12.0, 15.5)], st);
            p.line_segment([at(17.0, 10.5), at(12.0, 15.5)], st);
            p.line_segment([at(4.0, 20.0), at(20.0, 20.0)], st);
        }
        Icon::Tune => {
            for (y, x) in [(6.0, 15.0), (12.0, 8.0), (18.0, 13.0)] {
                p.line_segment([at(3.0, y), at(21.0, y)], Stroke::new(1.8 * u, c));
                p.circle_filled(at(x, y), 2.6 * u, c);
            }
        }
    }
}

fn arc(p: &Painter, c: Pos2, r: f32, st: Stroke) {
    let pts: Vec<Pos2> = (0..=12)
        .map(|i| {
            let a = -0.85 + 1.7 * i as f32 / 12.0;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(Shape::line(pts, st));
}

fn arc_left(p: &Painter, c: Pos2, r: f32, st: Stroke) {
    let pts: Vec<Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI - 0.85 + 1.7 * i as f32 / 12.0;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(Shape::line(pts, st));
}

/// Frameless icon button with a soft hover halo.
pub fn button(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size + 12.0), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(r.center(), size * 0.5 + 6.0, color.gamma_multiply(0.14));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    paint(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(size)), icon, color);
    resp
}

/// Filled pill button with a leading icon.
pub fn pill(ui: &mut Ui, icon: Icon, text: &str, fill: Color32, fg: Color32) -> Response {
    let font = egui::FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = vec2(galley.size().x + 44.0, 32.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let f = if resp.hovered() { fill.gamma_multiply(1.12) } else { fill };
    ui.painter().rect_filled(r, CornerRadius::same(16), f);
    paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 19.0, r.center().y), Vec2::splat(14.0)), icon, fg);
    ui.painter().galley(pos2(r.left() + 32.0, r.center().y - galley.size().y / 2.0), galley, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
