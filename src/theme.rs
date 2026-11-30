//! Wygląd aplikacji: paleta, czcionki, wektorowe ikony i własne komponenty interfejsu.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Rounding, FontFamily, FontId, Rect, Response, RichText, Sense, Shape, Stroke,
    Ui,
};
use std::f32::consts::TAU;

// ------------------------------------------------------------------ paleta

pub const BG: Color32 = Color32::from_rgb(14, 16, 20);
pub const PANEL: Color32 = Color32::from_rgb(20, 23, 29);
pub const CARD: Color32 = Color32::from_rgb(27, 31, 39);
pub const CARD_HI: Color32 = Color32::from_rgb(35, 40, 50);
pub const CARD_HOVER: Color32 = Color32::from_rgb(44, 50, 62);
pub const BORDER: Color32 = Color32::from_rgb(45, 51, 63);
pub const TEXT: Color32 = Color32::from_rgb(230, 233, 239);
pub const TEXT_DIM: Color32 = Color32::from_rgb(160, 168, 183);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(108, 116, 133);
pub const ACCENT: Color32 = Color32::from_rgb(255, 138, 61);
pub const ACCENT_HI: Color32 = Color32::from_rgb(255, 170, 100);
pub const GREEN: Color32 = Color32::from_rgb(74, 222, 128);
pub const YELLOW: Color32 = Color32::from_rgb(250, 204, 21);
pub const RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const BLUE: Color32 = Color32::from_rgb(96, 165, 250);

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

// ------------------------------------------------------------------ konfiguracja

pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(data));
    };
    add(&mut fonts, "noto", include_bytes!("../assets/fonts/NotoSans-Regular.ttf"));
    add(&mut fonts, "noto-semibold", include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf"));
    add(&mut fonts, "noto-bold", include_bytes!("../assets/fonts/NotoSans-Bold.ttf"));
    // DejaVu uzupełnia znaki, których nie ma w Noto Sans (→ − ≈ ≥ ∞)
    add(&mut fonts, "dejavu", include_bytes!("../assets/fonts/DejaVuSans.ttf"));
    let mut fallback: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    fallback.insert(0, "dejavu".into());
    let prop = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
    prop.insert(0, "dejavu".into());
    prop.insert(0, "noto".into());
    for (fam, font) in [("semibold", "noto-semibold"), ("bold", "noto-bold")] {
        let mut list = vec![font.to_string()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(FontFamily::Name(fam.into()), list);
    }
    ctx.set_fonts(fonts);

    ctx.style_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles = [
            (Heading, semibold(19.0)),
            (Body, FontId::proportional(13.5)),
            (Button, FontId::proportional(13.5)),
            (Small, FontId::proportional(11.5)),
            (Monospace, FontId::monospace(12.5)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size = vec2(36.0, 26.0);
        s.spacing.slider_width = 150.0;
        s.spacing.combo_width = 150.0;
        s.spacing.indent = 12.0;
        s.spacing.scroll = egui::style::ScrollStyle::thin();

        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_rounding = Rounding::same(12.0);
        v.menu_rounding = Rounding::same(10.0);
        v.extreme_bg_color = Color32::from_rgb(16, 18, 23);
        v.faint_bg_color = CARD;
        v.code_bg_color = CARD_HI;
        v.selection.bg_fill = alpha(ACCENT, 0.35);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT_HI;
        v.window_shadow = egui::epaint::Shadow { offset: vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(110) };
        v.popup_shadow = v.window_shadow;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        let r = Rounding::same(7.0);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = CARD;
        w.noninteractive.weak_bg_fill = CARD;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_DIM);
        w.noninteractive.rounding = r;
        w.inactive.bg_fill = CARD_HI;
        w.inactive.weak_bg_fill = CARD_HI;
        w.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(52, 59, 72));
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.rounding = r;
        w.hovered.bg_fill = CARD_HOVER;
        w.hovered.weak_bg_fill = CARD_HOVER;
        w.hovered.bg_stroke = Stroke::new(1.0, alpha(ACCENT, 0.6));
        w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.hovered.rounding = r;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = mix(CARD_HOVER, ACCENT, 0.25);
        w.active.weak_bg_fill = mix(CARD_HOVER, ACCENT, 0.25);
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.active.rounding = r;
        w.active.expansion = 0.0;
        w.open = w.active;
    });
}

// ------------------------------------------------------------------ ikony

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Cursor,
    Weight,
    Wall,
    Floor,
    Screw,
    Glue,
    Lean,
    Cube,
    Cylinder,
    Folder,
    Plus,
    Trash,
    Copy,
    Drop,
    Target,
    Play,
    Stop,
    Reset,
    Hook,
    Link,
    Crack,
    Heat,
    Warn,
    Parts,
    Close,
    Bolt,
    Spool,
    Layers,
    Export,
    Shield,
    Undo,
    Report,
    Chain,
    Rotate,
    Lattice,
}

/// Rysuje ikonę wektorowo w prostokącie `r` (ok. 16–22 px).
pub fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon, c: Color32) {
    let s = r.width().min(r.height());
    let c0 = r.center();
    let u = s / 16.0;
    let at = |x: f32, y: f32| pos2(c0.x + (x - 8.0) * u, c0.y + (y - 8.0) * u);
    let st = Stroke::new(1.5 * u.max(0.9), c);
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st));
    };
    let fill_poly = |pts: &[(f32, f32)], col: Color32| {
        p.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| at(x, y)).collect(), col, Stroke::NONE));
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32, round: f32| {
        p.rect_stroke(Rect::from_min_max(at(x0, y0), at(x1, y1)), round * u, st);
    };
    match icon {
        Icon::Cursor => {
            fill_poly(&[(4.0, 2.5), (12.5, 9.5), (8.5, 10.0), (6.5, 14.0)], c);
        }
        Icon::Weight => {
            p.circle_stroke(at(8.0, 3.5), 1.6 * u, st);
            fill_poly(&[(4.5, 6.0), (11.5, 6.0), (14.0, 14.0), (2.0, 14.0)], c);
        }
        Icon::Wall => {
            rect(2.0, 2.0, 14.0, 14.0, 1.0);
            line(&[(2.0, 6.0), (14.0, 6.0)]);
            line(&[(2.0, 10.0), (14.0, 10.0)]);
            line(&[(8.0, 2.0), (8.0, 6.0)]);
            line(&[(5.0, 6.0), (5.0, 10.0)]);
            line(&[(11.0, 6.0), (11.0, 10.0)]);
            line(&[(8.0, 10.0), (8.0, 14.0)]);
        }
        Icon::Floor => {
            rect(5.0, 3.0, 11.0, 9.5, 1.0);
            line(&[(1.5, 12.0), (14.5, 12.0)]);
            for x in [3.0, 6.5, 10.0, 13.5] {
                line(&[(x, 12.0), (x - 2.0, 14.5)]);
            }
        }
        Icon::Screw => {
            fill_poly(&[(3.5, 2.0), (12.5, 2.0), (12.5, 4.5), (3.5, 4.5)], c);
            line(&[(8.0, 4.5), (8.0, 14.5)]);
            for y in [6.5, 9.0, 11.5] {
                line(&[(5.5, y), (10.5, y + 1.3)]);
            }
        }
        Icon::Glue => {
            fill_poly(&[(5.0, 6.0), (11.0, 6.0), (11.0, 14.0), (5.0, 14.0)], c);
            fill_poly(&[(6.5, 3.0), (9.5, 3.0), (9.5, 6.0), (6.5, 6.0)], c);
            line(&[(8.0, 3.0), (8.0, 1.0)]);
        }
        Icon::Lean => {
            line(&[(13.0, 1.5), (13.0, 14.5)]);
            fill_poly(&[(4.0, 5.0), (12.0, 3.5), (12.0, 13.0), (4.0, 13.0)], alpha(c, 0.85));
        }
        Icon::Cube => {
            line(&[(8.0, 1.5), (14.0, 4.5), (14.0, 11.5), (8.0, 14.5), (2.0, 11.5), (2.0, 4.5), (8.0, 1.5)]);
            line(&[(2.0, 4.5), (8.0, 7.5), (14.0, 4.5)]);
            line(&[(8.0, 7.5), (8.0, 14.5)]);
        }
        Icon::Cylinder => {
            ellipse(p, at(8.0, 4.0), vec2(5.5 * u, 2.0 * u), st);
            line(&[(2.5, 4.0), (2.5, 12.0)]);
            line(&[(13.5, 4.0), (13.5, 12.0)]);
            let pts: Vec<_> = (0..=12).map(|i| {
                let a = i as f32 / 12.0 * std::f32::consts::PI;
                at(8.0 - 5.5 * a.cos(), 12.0 + 2.0 * a.sin())
            }).collect();
            p.add(Shape::line(pts, st));
        }
        Icon::Folder => {
            line(&[(1.5, 4.0), (6.0, 4.0), (7.5, 5.5), (14.5, 5.5), (14.5, 13.0), (1.5, 13.0), (1.5, 4.0)]);
            line(&[(1.5, 7.5), (14.5, 7.5)]);
        }
        Icon::Plus => {
            line(&[(8.0, 2.5), (8.0, 13.5)]);
            line(&[(2.5, 8.0), (13.5, 8.0)]);
        }
        Icon::Close => {
            line(&[(3.5, 3.5), (12.5, 12.5)]);
            line(&[(12.5, 3.5), (3.5, 12.5)]);
        }
        Icon::Trash => {
            line(&[(2.5, 4.0), (13.5, 4.0)]);
            line(&[(6.0, 4.0), (6.5, 2.0), (9.5, 2.0), (10.0, 4.0)]);
            line(&[(4.0, 4.0), (5.0, 14.0), (11.0, 14.0), (12.0, 4.0)]);
            line(&[(8.0, 6.5), (8.0, 11.5)]);
        }
        Icon::Copy => {
            rect(2.0, 5.0, 10.5, 14.0, 1.5);
            line(&[(5.5, 5.0), (5.5, 2.0), (14.0, 2.0), (14.0, 10.5), (10.5, 10.5)]);
        }
        Icon::Drop => {
            line(&[(8.0, 1.5), (8.0, 10.0)]);
            line(&[(4.5, 6.5), (8.0, 10.0), (11.5, 6.5)]);
            fill_poly(&[(2.0, 12.0), (14.0, 12.0), (14.0, 14.5), (2.0, 14.5)], c);
        }
        Icon::Target => {
            p.circle_stroke(at(8.0, 8.0), 5.0 * u, st);
            p.circle_filled(at(8.0, 8.0), 1.6 * u, c);
            for (a, b) in [((8.0, 0.5), (8.0, 3.0)), ((8.0, 13.0), (8.0, 15.5)), ((0.5, 8.0), (3.0, 8.0)), ((13.0, 8.0), (15.5, 8.0))] {
                line(&[a, b]);
            }
        }
        Icon::Play => fill_poly(&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)], c),
        Icon::Stop => fill_poly(&[(3.5, 3.5), (12.5, 3.5), (12.5, 12.5), (3.5, 12.5)], c),
        Icon::Reset => {
            let pts: Vec<_> = (0..=20)
                .map(|i| {
                    let a = 0.3 + i as f32 / 20.0 * 1.65 * std::f32::consts::PI;
                    at(8.0 + 5.5 * a.cos(), 8.0 + 5.5 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, st));
            fill_poly(&[(13.8, 6.5), (13.5, 1.8), (9.8, 4.6)], c);
        }
        Icon::Hook => {
            rect(2.0, 1.5, 5.5, 14.5, 1.0);
            line(&[(5.5, 7.0), (12.0, 7.0), (12.0, 4.0)]);
        }
        Icon::Link => {
            ellipse(p, at(5.5, 8.0), vec2(4.0 * u, 2.6 * u), st);
            ellipse(p, at(10.5, 8.0), vec2(4.0 * u, 2.6 * u), st);
        }
        Icon::Crack => {
            line(&[(8.5, 1.0), (6.0, 6.0), (10.0, 8.0), (6.5, 15.0)]);
            line(&[(10.0, 8.0), (14.0, 9.0)]);
            line(&[(6.0, 6.0), (2.0, 5.0)]);
        }
        Icon::Heat => {
            p.circle_filled(at(8.0, 12.0), 2.8 * u, c);
            rect(6.6, 1.5, 9.4, 10.5, 1.4);
            line(&[(11.0, 4.0), (13.0, 4.0)]);
            line(&[(11.0, 7.0), (13.0, 7.0)]);
        }
        Icon::Warn => {
            line(&[(8.0, 1.5), (15.0, 14.0), (1.0, 14.0), (8.0, 1.5)]);
            line(&[(8.0, 6.0), (8.0, 10.0)]);
            p.circle_filled(at(8.0, 12.0), 0.9 * u, c);
        }
        Icon::Parts => {
            rect(1.5, 6.0, 8.5, 13.5, 1.0);
            rect(7.5, 2.5, 14.5, 9.5, 1.0);
        }
        Icon::Bolt => fill_poly(&[(9.5, 1.0), (3.0, 9.0), (7.5, 9.0), (6.5, 15.0), (13.0, 7.0), (8.5, 7.0)], c),
        Icon::Spool => {
            // szpula filamentu z wychodzącą nitką
            ellipse(p, at(6.5, 8.0), egui::vec2(4.5 * u, 6.0 * u), st);
            ellipse(p, at(6.5, 8.0), egui::vec2(1.6 * u, 2.2 * u), st);
            line(&[(6.5, 2.0), (11.5, 2.0)]);
            line(&[(6.5, 14.0), (11.5, 14.0)]);
            line(&[(11.5, 2.0), (11.5, 14.0)]);
            line(&[(11.5, 10.0), (15.0, 13.5)]);
        }
        Icon::Layers => {
            for y in [3.5, 7.0, 10.5] {
                line(&[(2.0, y + 1.5), (8.0, y - 1.0), (14.0, y + 1.5), (8.0, y + 4.0), (2.0, y + 1.5)]);
            }
        }
        Icon::Export => {
            line(&[(8.0, 10.0), (8.0, 1.5)]);
            line(&[(4.5, 5.0), (8.0, 1.5), (11.5, 5.0)]);
            line(&[(2.0, 9.0), (2.0, 14.0), (14.0, 14.0), (14.0, 9.0)]);
        }
        Icon::Shield => {
            line(&[(8.0, 1.5), (14.0, 4.0), (13.0, 10.0), (8.0, 14.5), (3.0, 10.0), (2.0, 4.0), (8.0, 1.5)]);
            line(&[(5.0, 8.0), (7.3, 10.3), (11.0, 5.8)]);
        }
        Icon::Undo => {
            line(&[(4.5, 3.0), (2.0, 6.0), (5.0, 8.5)]);
            line(&[(2.0, 6.0), (10.0, 6.0), (12.5, 7.0), (14.0, 9.5), (13.0, 12.5), (10.0, 14.0), (5.0, 14.0)]);
        }
        Icon::Report => {
            rect(3.0, 1.5, 13.0, 14.5, 1.5);
            line(&[(5.5, 5.0), (10.5, 5.0)]);
            line(&[(5.5, 8.0), (10.5, 8.0)]);
            line(&[(5.5, 11.0), (8.5, 11.0)]);
        }
        Icon::Chain => {
            line(&[(2.0, 3.0), (5.0, 7.0), (3.5, 9.0), (6.0, 14.0)]);
            line(&[(8.0, 2.0), (10.0, 6.0), (8.5, 8.5), (11.0, 14.0)]);
            line(&[(13.0, 2.5), (14.5, 6.0)]);
        }
        Icon::Lattice => {
            // kratownica – lekka konstrukcja
            line(&[(1.5, 13.5), (14.5, 13.5), (8.0, 2.5), (1.5, 13.5)]);
            line(&[(4.75, 8.0), (11.25, 8.0)]);
            line(&[(4.75, 8.0), (8.0, 13.5), (11.25, 8.0)]);
        }
        Icon::Rotate => {
            let pts: Vec<_> = (0..=24)
                .map(|i| {
                    let a = (-60.0 + i as f32 * 12.5_f32).to_radians();
                    pos2(c0.x + 5.5 * u * a.cos(), c0.y + 5.5 * u * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, st));
            line(&[(10.0, 1.5), (11.0, 3.4), (8.8, 4.6)]);
        }
    }
}

fn ellipse(p: &egui::Painter, c: egui::Pos2, r: egui::Vec2, st: Stroke) {
    let pts: Vec<_> = (0..=32).map(|i| {
        let a = i as f32 / 32.0 * TAU;
        pos2(c.x + r.x * a.cos(), c.y + r.y * a.sin())
    }).collect();
    p.add(Shape::line(pts, st));
}

// ------------------------------------------------------------------ komponenty

/// Przycisk z samą ikoną w stylu `tool_button` (do wąskich pasków).
pub fn tool_icon(ui: &mut Ui, icon: Icon, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 30.0), Sense::click());
    paint_button(ui, rect, &resp, selected);
    let col = if selected { ACCENT_HI } else if resp.hovered() { Color32::WHITE } else { TEXT_DIM };
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), icon, col);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Przycisk z ikoną i tekstem; `selected` = podświetlony akcentem.
pub fn tool_button(ui: &mut Ui, icon: Icon, text: &str, selected: bool) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, TEXT);
    let size = vec2(galley.size().x + 38.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_button(ui, rect, &resp, selected);
    let col = if selected { ACCENT_HI } else if resp.hovered() { Color32::WHITE } else { TEXT_DIM };
    paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(16.0, 16.0)), icon, col);
    let tc = if selected { Color32::WHITE } else { TEXT };
    ui.painter().galley(pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0), galley, tc);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_button(ui: &Ui, rect: Rect, resp: &Response, selected: bool) {
    let (fill, stroke) = if selected {
        (mix(CARD_HI, ACCENT, 0.22), Stroke::new(1.0, alpha(ACCENT, 0.9)))
    } else if resp.is_pointer_button_down_on() {
        (mix(CARD_HOVER, ACCENT, 0.15), Stroke::new(1.0, alpha(ACCENT, 0.6)))
    } else if resp.hovered() {
        (CARD_HOVER, Stroke::new(1.0, Color32::from_rgb(70, 78, 94)))
    } else {
        (CARD_HI, Stroke::new(1.0, Color32::from_rgb(50, 57, 70)))
    };
    ui.painter().rect(rect, 8.0, fill, stroke);
}

/// Kwadratowy przycisk z samą ikoną.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, CARD_HOVER);
    }
    let col = if resp.hovered() { if icon == Icon::Trash || icon == Icon::Close { RED } else { Color32::WHITE } } else { TEXT_FAINT };
    paint_icon(ui.painter(), rect.shrink(6.0), icon, col);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Duży kafelek wyboru (ikona nad tekstem).
pub fn tile(ui: &mut Ui, icon: Icon, title: &str, sub: &str, selected: bool, width: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 62.0), Sense::click());
    paint_button(ui, rect, &resp, selected);
    let ic = if selected { ACCENT_HI } else if resp.hovered() { ACCENT } else { TEXT_DIM };
    paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(20.0, 20.0)), icon, ic);
    let p = ui.painter();
    p.text(pos2(rect.left() + 40.0, rect.center().y - 8.0), Align2::LEFT_CENTER, title, semibold(13.0), TEXT);
    p.text(pos2(rect.left() + 40.0, rect.center().y + 9.0), Align2::LEFT_CENTER, sub, FontId::proportional(11.0), TEXT_FAINT);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Główny przycisk akcji (pełny akcent).
pub fn primary_button(ui: &mut Ui, icon: Icon, text: &str, enabled: bool, height: f32) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, height), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let base = if !enabled {
        Color32::from_rgb(70, 60, 54)
    } else if resp.is_pointer_button_down_on() {
        mix(ACCENT, Color32::BLACK, 0.15)
    } else if resp.hovered() {
        ACCENT_HI
    } else {
        ACCENT
    };
    // delikatny gradient
    let mut mesh = egui::Mesh::default();
    let top = mix(base, Color32::WHITE, 0.10);
    let bottom = mix(base, Color32::BLACK, 0.10);
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.rect_filled(rect, 10.0, base);
    p.add(Shape::mesh(mesh));
    p.rect_filled(rect.shrink2(vec2(0.0, 0.0)), 10.0, Color32::TRANSPARENT);
    // zaokrąglenie: zamaskuj rogi gradientu tłem panelu
    p.rect_stroke(rect.expand(1.0), 11.0, Stroke::new(2.5, PANEL));
    let tc = if enabled { Color32::from_rgb(28, 16, 8) } else { TEXT_FAINT };
    let galley = p.layout_no_wrap(text.to_string(), semibold(15.0), tc);
    let total = galley.size().x + 26.0;
    let x0 = rect.center().x - total / 2.0;
    paint_icon(p, Rect::from_center_size(pos2(x0 + 8.0, rect.center().y), vec2(16.0, 16.0)), icon, tc);
    p.galley(pos2(x0 + 26.0, rect.center().y - galley.size().y / 2.0), galley, tc);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Karta sekcji z numerowanym nagłówkiem, zwijana.
pub fn section(ui: &mut Ui, num: usize, icon: Icon, title: &str, subtitle: &str, body: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("section", num));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    egui::Frame::none()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .rounding(12.0)
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            let p = ui.painter();
            let badge = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(30.0, 30.0));
            p.rect_filled(badge, 9.0, alpha(ACCENT, 0.16));
            paint_icon(p, badge.shrink(7.0), icon, ACCENT);
            p.text(pos2(rect.left() + 40.0, rect.top() + 9.0), Align2::LEFT_CENTER, format!("{num}. {title}"), semibold(14.5), TEXT);
            p.text(pos2(rect.left() + 40.0, rect.bottom() - 6.0), Align2::LEFT_CENTER, subtitle, FontId::proportional(11.5), TEXT_FAINT);
            // strzałka
            let open = state.openness(ui.ctx());
            let c = pos2(rect.right() - 10.0, rect.center().y);
            let rot = egui::emath::Rot2::from_angle((1.0 - open) * -std::f32::consts::FRAC_PI_2);
            let pts = [vec2(-4.0, -2.0), vec2(0.0, 2.5), vec2(4.0, -2.0)].map(|v| c + rot * v);
            p.add(Shape::line(pts.to_vec(), Stroke::new(1.6, if resp.hovered() { TEXT } else { TEXT_FAINT })));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                state.toggle(ui);
            }
            state.show_body_unindented(ui, |ui| {
                ui.add_space(6.0);
                body(ui);
            });
        });
    ui.add_space(8.0);
}

/// Wewnętrzna karta (np. pojedyncze obciążenie).
pub fn sub_card<R>(ui: &mut Ui, accent: Color32, body: impl FnOnce(&mut Ui) -> R) -> R {
    let resp = egui::Frame::none()
        .fill(CARD_HI)
        .stroke(Stroke::new(1.0, Color32::from_rgb(50, 57, 70)))
        .rounding(9.0)
        .inner_margin(egui::Margin { left: 13.0, right: 8.0, top: 8.0, bottom: 8.0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        });
    let r = resp.response.rect;
    ui.painter().rect_filled(
        Rect::from_min_max(pos2(r.left() + 4.0, r.top() + 8.0), pos2(r.left() + 7.0, r.bottom() - 8.0)),
        2.0,
        accent,
    );
    resp.inner
}

/// Nagłówek podsekcji.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(text.to_uppercase()).font(semibold(10.5)).color(TEXT_FAINT));
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(TEXT_FAINT));
}

/// Wiersz: etykieta o stałej szerokości + zawartość.
pub fn row<R>(ui: &mut Ui, label: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(78.0, 22.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(12.5), TEXT_DIM);
        body(ui)
    })
    .inner
}

/// Przełącznik segmentowy.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    let w = ui.available_width();
    let h = 26.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().rect(rect, 8.0, Color32::from_rgb(17, 20, 25), Stroke::new(1.0, BORDER));
    let n = options.len() as f32;
    let seg = (rect.width() - 4.0) / n;
    for (i, (v, label)) in options.iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.left() + 2.0 + seg * i as f32, rect.top() + 2.0), vec2(seg, h - 4.0));
        let resp = ui.interact(r, ui.id().with(("seg", label, i)), Sense::click());
        let sel = *value == *v;
        if sel {
            ui.painter().rect_filled(r, 6.0, mix(CARD_HOVER, ACCENT, 0.3));
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 6.0, CARD_HI);
        }
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            *label,
            if sel { semibold(12.5) } else { FontId::proportional(12.5) },
            if sel { Color32::WHITE } else { TEXT_DIM },
        );
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !sel {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// Przełącznik on/off w stylu iOS.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, *on);
    let sw = Rect::from_min_size(pos2(rect.right() - 36.0, rect.center().y - 9.0), vec2(36.0, 18.0));
    let p = ui.painter();
    p.rect_filled(sw, 9.0, mix(Color32::from_rgb(60, 66, 80), ACCENT, t));
    p.circle_filled(pos2(sw.left() + 9.0 + t * 18.0, sw.center().y), 7.0, Color32::WHITE);
    p.text(rect.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(13.0), TEXT);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        *on = !*on;
        return true;
    }
    false
}

/// Kafelek statystyki.
pub fn stat(ui: &mut Ui, label: &str, value: &str, color: Color32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 54.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, 9.0, CARD_HI, Stroke::new(1.0, Color32::from_rgb(50, 57, 70)));
    p.text(pos2(rect.left() + 10.0, rect.top() + 15.0), Align2::LEFT_CENTER, label, FontId::proportional(11.0), TEXT_FAINT);
    p.text(pos2(rect.left() + 10.0, rect.bottom() - 17.0), Align2::LEFT_CENTER, value, semibold(16.0), color);
}

/// Pigułka z tekstem.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), semibold(11.5), color);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(18.0, 8.0), Sense::hover());
    ui.painter().rect(rect, 20.0, alpha(color, 0.14), Stroke::new(1.0, alpha(color, 0.5)));
    ui.painter().circle_filled(pos2(rect.left() + 8.0, rect.center().y), 2.5, color);
    ui.painter().galley(pos2(rect.left() + 13.0, rect.top() + 4.0), galley, color);
}

/// Komunikat z ikoną (ostrzeżenie / błąd / info).
pub fn callout(ui: &mut Ui, icon: Icon, color: Color32, text: &str) {
    egui::Frame::none()
        .fill(alpha(color, 0.09))
        .stroke(Stroke::new(1.0, alpha(color, 0.35)))
        .rounding(8.0)
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint_icon(ui.painter(), r, icon, color);
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(mix(color, TEXT, 0.45))).wrap());
            });
        });
}

/// Wskaźnik współczynnika bezpieczeństwa (0…4+), strefy czerwona / żółta / zielona.
pub fn safety_gauge(ui: &mut Ui, sf: f64) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
    let p = ui.painter();
    let bar = Rect::from_min_max(pos2(rect.left(), rect.top() + 4.0), pos2(rect.right(), rect.top() + 14.0));
    let max = 4.0;
    let x = |v: f64| bar.left() + bar.width() * (v.min(max) / max) as f32;
    let zones = [(0.0, 1.0, RED), (1.0, 2.0, YELLOW), (2.0, max, GREEN)];
    for (a, b, c) in zones {
        p.rect_filled(Rect::from_min_max(pos2(x(a), bar.top()), pos2(x(b), bar.bottom())), 0.0, alpha(c, 0.28));
    }
    p.rect_stroke(bar, 5.0, Stroke::new(1.0, BORDER));
    let xv = x(sf.max(0.0));
    let col = if sf >= 2.0 { GREEN } else if sf >= 1.0 { YELLOW } else { RED };
    p.rect_filled(Rect::from_min_max(bar.left_top(), pos2(xv, bar.bottom())), 4.0, alpha(col, 0.9));
    p.add(Shape::convex_polygon(
        vec![pos2(xv, bar.bottom() + 1.0), pos2(xv - 5.0, bar.bottom() + 7.0), pos2(xv + 5.0, bar.bottom() + 7.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    for v in [0.0, 1.0, 2.0, 3.0, 4.0] {
        let t = if v >= 4.0 { "4+".to_string() } else { format!("{v:.0}") };
        p.text(pos2(x(v), rect.bottom() - 4.0), Align2::CENTER_CENTER, t, FontId::proportional(10.0), TEXT_FAINT);
    }
}

/// Pasek legendy mapy kolorów.
pub fn heat_legend(p: &egui::Painter, rect: Rect, heat: impl Fn(f32) -> [f32; 4]) {
    let n = 48;
    let mut mesh = egui::Mesh::default();
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let c = heat(t * 0.999);
        let col = Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
        let x = rect.left() + rect.width() * t;
        mesh.colored_vertex(pos2(x, rect.top()), col);
        mesh.colored_vertex(pos2(x, rect.bottom()), col);
        if i > 0 {
            let k = (i * 2) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    p.rect_stroke(rect, 3.0, Stroke::new(1.0, Color32::from_black_alpha(120)));
}

/// Pionowy gradient tła.
pub fn gradient(p: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}

/// Logo: kowadło z błyskawicą.
pub fn logo(p: &egui::Painter, c: egui::Pos2, s: f32) {
    let r = Rect::from_center_size(c, vec2(s, s));
    p.rect_filled(r, s * 0.28, ACCENT);
    let u = s / 16.0;
    let at = |x: f32, y: f32| pos2(r.left() + x * u, r.top() + y * u);
    let dark = Color32::from_rgb(30, 18, 10);
    p.add(Shape::convex_polygon(vec![at(3.0, 6.0), at(13.5, 6.0), at(11.5, 9.0), at(5.0, 9.0)], dark, Stroke::NONE));
    p.add(Shape::convex_polygon(vec![at(6.5, 9.0), at(9.5, 9.0), at(10.5, 12.5), at(5.5, 12.5)], dark, Stroke::NONE));
    p.add(Shape::convex_polygon(vec![at(4.0, 12.5), at(12.0, 12.5), at(12.0, 13.8), at(4.0, 13.8)], dark, Stroke::NONE));
}

/// Ramka nakładki pływającej nad widokiem 3D.
pub fn overlay_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(Color32::from_rgba_unmultiplied(22, 25, 31, 235))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 78, 94, 160)))
        .rounding(12.0)
        .shadow(egui::epaint::Shadow { offset: vec2(0.0, 6.0), blur: 18.0, spread: 0.0, color: Color32::from_black_alpha(90) })
        .inner_margin(egui::Margin::same(6.0))
}
