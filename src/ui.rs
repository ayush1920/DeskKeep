use crate::config::BackdropKind;
use crate::tasks::{UsageHistory, tdp_y_axis_max};
use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TreeAction {
    None,
    Toggle,
    Expand,
    Collapse,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MainTab {
    Hub,
    Tasks,
    Settings,
}

impl MainTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hub => "Hub",
            Self::Tasks => "Tasks",
            Self::Settings => "Settings",
        }
    }
    pub fn icon(self) -> IconKind {
        match self {
            Self::Hub => IconKind::Monitor,
            Self::Tasks => IconKind::Tasks,
            Self::Settings => IconKind::Settings,
        }
    }
    pub fn all() -> [Self; 3] {
        [Self::Hub, Self::Tasks, Self::Settings]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Connection,
    AppsAndKvm,
}

impl SettingsSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Connection => "Connection",
            Self::AppsAndKvm => "Apps & KVM",
        }
    }
    pub fn all() -> [Self; 3] {
        [Self::Appearance, Self::Connection, Self::AppsAndKvm]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Monitor,
    Cast,
    Virtual,
    Stop,
    Speaker,
    Mouse,
    Res,
    Music,
    Globe,
    Terminal,
    Tasks,
    Settings,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub window_bg: egui::Color32,
    pub row_hover: egui::Color32,
    pub row_active: egui::Color32,
    pub control_bg: egui::Color32,
    pub control_hover: egui::Color32,
    pub input_bg: egui::Color32,
    pub hairline: egui::Color32,
    pub text: egui::Color32,
    pub text_muted: egui::Color32,
    pub text_faint: egui::Color32,
    pub accent: egui::Color32,
    pub accent_border: egui::Color32,
    pub thumb_ring: egui::Color32,
    pub dot_ok: egui::Color32,
    pub dot_audio: egui::Color32,
    pub dot_idle: egui::Color32,
    pub danger: egui::Color32,
    pub danger_bg: egui::Color32,
}

fn rgba_pm(r: u8, g: u8, b: u8, a: u8) -> egui::Color32 {
    let f = a as f32 / 255.0;
    egui::Color32::from_rgba_premultiplied(
        (r as f32 * f).round() as u8,
        (g as f32 * f).round() as u8,
        (b as f32 * f).round() as u8,
        a,
    )
}

impl Palette {
    /// Flat slate-blue (#6E95B8) design tokens calibrated for Windows 11 Mica/Acrylic surfaces.
    pub fn resolve(dark: bool, backdrop: BackdropKind, tint_opacity_pct: u8) -> Self {
        let solid = backdrop == BackdropKind::Solid;
        let acrylic = backdrop == BackdropKind::Acrylic;
        let a = ((tint_opacity_pct.clamp(20, 95) as f32 / 100.0) * 255.0).round() as u8;

        if dark {
            Self {
                window_bg: if solid {
                    egui::Color32::from_rgb(26, 28, 30) // #1A1C1E
                } else if acrylic {
                    rgba_pm(18, 20, 22, a) // #121416 translucent glass
                } else {
                    // Let native Windows 11 Mica wallpaper tint shine through unsmothered
                    egui::Color32::TRANSPARENT
                },
                row_hover: rgba_pm(255, 255, 255, if acrylic { 20 } else { 15 }),
                row_active: rgba_pm(110, 149, 184, if acrylic { 64 } else { 52 }), // #6E95B8 tint
                control_bg: if solid {
                    egui::Color32::from_rgb(36, 39, 43) // #24272B
                } else {
                    rgba_pm(255, 255, 255, if acrylic { 18 } else { 14 })
                },
                control_hover: if solid {
                    egui::Color32::from_rgb(44, 48, 53) // #2C3035
                } else {
                    rgba_pm(255, 255, 255, if acrylic { 32 } else { 24 })
                },
                input_bg: if solid {
                    egui::Color32::from_rgb(30, 32, 34) // #1E2022
                } else {
                    rgba_pm(12, 14, 16, 118)
                },
                hairline: if solid {
                    egui::Color32::from_rgb(46, 50, 56) // #2E3238
                } else {
                    rgba_pm(255, 255, 255, if acrylic { 34 } else { 24 })
                },
                text: egui::Color32::from_rgb(226, 226, 229), // #E2E2E5
                text_muted: egui::Color32::from_rgb(166, 172, 179), // #A6ACB3
                text_faint: egui::Color32::from_rgb(132, 138, 146),
                accent: egui::Color32::from_rgb(163, 203, 240), // #A3CBF0
                accent_border: egui::Color32::from_rgb(110, 149, 184), // #6E95B8
                thumb_ring: egui::Color32::from_rgb(232, 238, 244),
                dot_ok: egui::Color32::from_rgb(95, 184, 120), // #5FB878
                dot_audio: egui::Color32::from_rgb(110, 149, 184), // #6E95B8
                dot_idle: egui::Color32::from_rgb(112, 118, 126),
                danger: egui::Color32::from_rgb(201, 107, 112), // #C96B70
                danger_bg: rgba_pm(201, 107, 112, 54),
            }
        } else {
            Self {
                window_bg: if solid {
                    egui::Color32::from_rgb(249, 249, 252) // #F9F9FC
                } else if acrylic {
                    rgba_pm(249, 249, 252, a)
                } else {
                    // Let native Windows 11 Mica wallpaper tint shine through unsmothered
                    egui::Color32::TRANSPARENT
                },
                row_hover: rgba_pm(26, 28, 30, 14),
                row_active: rgba_pm(58, 98, 130, 36), // #3A6282 tint
                control_bg: if solid {
                    egui::Color32::from_rgb(238, 237, 240) // #EEEDF0
                } else if acrylic {
                    rgba_pm(255, 255, 255, 86)
                } else {
                    rgba_pm(0, 0, 0, 12)
                },
                control_hover: if solid {
                    egui::Color32::from_rgb(232, 232, 235) // #E8E8EB
                } else if acrylic {
                    rgba_pm(255, 255, 255, 132)
                } else {
                    rgba_pm(0, 0, 0, 22)
                },
                input_bg: if solid {
                    egui::Color32::from_rgb(255, 255, 255)
                } else {
                    rgba_pm(255, 255, 255, 150)
                },
                hairline: if solid {
                    egui::Color32::from_rgb(194, 199, 206) // #C2C7CE
                } else {
                    rgba_pm(0, 0, 0, if acrylic { 34 } else { 24 })
                },
                text: egui::Color32::from_rgb(26, 28, 30), // #1A1C1E
                text_muted: egui::Color32::from_rgb(66, 71, 77), // #42474D
                text_faint: egui::Color32::from_rgb(92, 98, 106),
                accent: egui::Color32::from_rgb(58, 98, 130), // #3A6282
                accent_border: egui::Color32::from_rgb(58, 98, 130),
                thumb_ring: egui::Color32::WHITE,
                dot_ok: egui::Color32::from_rgb(46, 136, 76),
                dot_audio: egui::Color32::from_rgb(58, 98, 130),
                dot_idle: egui::Color32::from_rgb(122, 128, 136),
                danger: egui::Color32::from_rgb(186, 26, 26), // #BA1A1A
                danger_bg: rgba_pm(186, 26, 26, 32),
            }
        }
    }
}

/// Crisp vector line icons drawn natively so glyphs never miss or blur at any DPI.
pub fn draw_icon(painter: &egui::Painter, kind: IconKind, c: egui::Pos2, s: f32, col: egui::Color32) {
    let st = egui::Stroke::new(1.25_f32, col);
    let h = s * 0.5;
    match kind {
        IconKind::Monitor => {
            let r = egui::Rect::from_center_size(egui::pos2(c.x, c.y - h * 0.14), egui::vec2(s * 0.96, s * 0.68));
            painter.rect_stroke(r, 1.4, st, egui::StrokeKind::Middle);
            painter.line_segment([egui::pos2(c.x, r.bottom()), egui::pos2(c.x, c.y + h * 0.72)], st);
            painter.line_segment([egui::pos2(c.x - h * 0.42, c.y + h * 0.72), egui::pos2(c.x + h * 0.42, c.y + h * 0.72)], st);
        }
        IconKind::Cast => {
            let r = egui::Rect::from_center_size(c, egui::vec2(s * 0.96, s * 0.76));
            painter.line_segment([egui::pos2(r.left(), r.top() + h * 0.35), egui::pos2(r.left(), r.top())], st);
            painter.line_segment([egui::pos2(r.left(), r.top()), egui::pos2(r.right(), r.top())], st);
            painter.line_segment([egui::pos2(r.right(), r.top()), egui::pos2(r.right(), r.bottom())], st);
            painter.line_segment([egui::pos2(r.right(), r.bottom()), egui::pos2(r.left() + h * 0.95, r.bottom())], st);
            let ox = r.left() + 0.5;
            let oy = r.bottom() - 0.5;
            painter.circle_filled(egui::pos2(ox + 0.6, oy - 0.6), 1.0, col);
            painter.line_segment([egui::pos2(ox, oy - h * 0.52), egui::pos2(ox + h * 0.52, oy)], st);
            painter.line_segment([egui::pos2(ox, oy - h * 0.88), egui::pos2(ox + h * 0.88, oy)], st);
        }
        IconKind::Virtual => {
            let r = egui::Rect::from_center_size(egui::pos2(c.x, c.y - h * 0.14), egui::vec2(s * 0.9, s * 0.64));
            painter.rect_stroke(r, 1.4, st, egui::StrokeKind::Middle);
            painter.line_segment([egui::pos2(c.x - h * 0.35, c.y + h * 0.7), egui::pos2(c.x + h * 0.35, c.y + h * 0.7)], st);
        }
        IconKind::Stop => {
            painter.circle_stroke(c, h * 0.85, st);
            painter.rect_filled(egui::Rect::from_center_size(c, egui::vec2(s * 0.36, s * 0.36)), 0.8, col);
        }
        IconKind::Speaker => {
            let body = vec![
                egui::pos2(c.x - h * 0.65, c.y - h * 0.28),
                egui::pos2(c.x - h * 0.22, c.y - h * 0.28),
                egui::pos2(c.x + h * 0.18, c.y - h * 0.64),
                egui::pos2(c.x + h * 0.18, c.y + h * 0.64),
                egui::pos2(c.x - h * 0.22, c.y + h * 0.28),
                egui::pos2(c.x - h * 0.65, c.y + h * 0.28),
            ];
            painter.add(egui::Shape::closed_line(body, st));
            painter.line_segment([egui::pos2(c.x + h * 0.52, c.y - h * 0.28), egui::pos2(c.x + h * 0.52, c.y + h * 0.28)], st);
            painter.line_segment([egui::pos2(c.x + h * 0.82, c.y - h * 0.5), egui::pos2(c.x + h * 0.82, c.y + h * 0.5)], st);
        }
        IconKind::Mouse => {
            let r = egui::Rect::from_center_size(c, egui::vec2(s * 0.62, s * 0.96));
            painter.rect_stroke(r, s * 0.31, st, egui::StrokeKind::Middle);
            painter.line_segment([egui::pos2(c.x, r.top() + 2.2), egui::pos2(c.x, r.top() + s * 0.38)], st);
        }
        IconKind::Res => {
            let r = egui::Rect::from_center_size(c, egui::vec2(s * 0.94, s * 0.74));
            painter.rect_stroke(r, 1.2, st, egui::StrokeKind::Middle);
            painter.line_segment([egui::pos2(r.left() + 2.2, r.top() + 2.2), egui::pos2(r.right() - 2.2, r.bottom() - 2.2)], st);
        }
        IconKind::Music => {
            let x1 = c.x - h * 0.22;
            let x2 = c.x + h * 0.5;
            painter.line_segment([egui::pos2(x1, c.y + h * 0.5), egui::pos2(x1, c.y - h * 0.55)], st);
            painter.line_segment([egui::pos2(x2, c.y + h * 0.35), egui::pos2(x2, c.y - h * 0.72)], st);
            painter.line_segment([egui::pos2(x1, c.y - h * 0.55), egui::pos2(x2, c.y - h * 0.72)], st);
            painter.circle_filled(egui::pos2(x1 - h * 0.24, c.y + h * 0.56), h * 0.26, col);
            painter.circle_filled(egui::pos2(x2 - h * 0.24, c.y + h * 0.42), h * 0.26, col);
        }
        IconKind::Globe => {
            painter.circle_stroke(c, h * 0.85, st);
            painter.line_segment([egui::pos2(c.x - h * 0.85, c.y), egui::pos2(c.x + h * 0.85, c.y)], st);
            painter.line_segment([egui::pos2(c.x, c.y - h * 0.85), egui::pos2(c.x, c.y + h * 0.85)], st);
            painter.add(egui::Shape::ellipse_stroke(c, egui::vec2(h * 0.42, h * 0.85), st));
        }
        IconKind::Terminal => {
            let r = egui::Rect::from_center_size(c, egui::vec2(s * 0.94, s * 0.76));
            painter.rect_stroke(r, 1.4, st, egui::StrokeKind::Middle);
            painter.line_segment([egui::pos2(r.left() + 2.5, c.y - 2.0), egui::pos2(c.x - 0.5, c.y)], st);
            painter.line_segment([egui::pos2(c.x - 0.5, c.y), egui::pos2(r.left() + 2.5, c.y + 2.0)], st);
            painter.line_segment([egui::pos2(c.x + 1.0, c.y + 2.2), egui::pos2(r.right() - 2.5, c.y + 2.2)], st);
        }
        IconKind::Tasks => {
            let y1 = c.y - h * 0.48;
            let y2 = c.y;
            let y3 = c.y + h * 0.48;
            for y in [y1, y2, y3] {
                painter.circle_filled(egui::pos2(c.x - h * 0.65, y), 1.0, col);
                painter.line_segment([egui::pos2(c.x - h * 0.3, y), egui::pos2(c.x + h * 0.8, y)], st);
            }
        }
        IconKind::Settings => {
            painter.circle_stroke(c, h * 0.48, st);
            for i in 0..6 {
                let ang = (i as f32) * std::f32::consts::PI / 3.0;
                let p1 = egui::pos2(c.x + ang.cos() * h * 0.58, c.y + ang.sin() * h * 0.58);
                let p2 = egui::pos2(c.x + ang.cos() * h * 0.92, c.y + ang.sin() * h * 0.92);
                painter.line_segment([p1, p2], st);
            }
        }
    }
}

pub fn infer_launcher_icon(name: &str) -> IconKind {
    let n = name.to_lowercase();
    if n.contains("music") || n.contains("aeri") || n.contains("spotify") || n.contains("audio") {
        IconKind::Music
    } else if n.contains("chrome") || n.contains("browser") || n.contains("web") || n.contains("firefox") {
        IconKind::Globe
    } else {
        IconKind::Terminal
    }
}

pub fn hairline(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        egui::Stroke::new(1.0_f32, p.hairline),
    );
}

pub fn section_label(ui: &mut egui::Ui, text: &str, p: &Palette) {
    ui.label(egui::RichText::new(text).size(10.0).color(p.text_faint));
}

pub fn draw_focus_ring(ui: &egui::Ui, rect: egui::Rect, radius: f32, p: &Palette) {
    ui.painter().rect_stroke(
        rect.expand(1.0),
        radius + 1.0,
        egui::Stroke::new(1.5_f32, p.accent),
        egui::StrokeKind::Outside,
    );
}

/// True on mouse click or when focused widget receives unmodified Enter / Space.
pub fn keyboard_activated(ui: &egui::Ui, resp: &egui::Response) -> bool {
    if resp.clicked() {
        return true;
    }
    if resp.has_focus() {
        return ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
        });
    }
    false
}

pub fn nav_tab(ui: &mut egui::Ui, tab: MainTab, active: bool, width: f32, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 32.0), egui::Sense::click());
    if resp.gained_focus() {
        ui.ctx().request_repaint();
    }
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    if ui.is_rect_visible(rect) {
        if resp.hovered() && !active {
            ui.painter()
                .rect_filled(rect.shrink2(egui::vec2(4.0, 4.0)), 4.0_f32, p.row_hover);
        }
        let fg = if active { p.text } else { p.text_muted };
        let icon_col = if active { p.accent } else { p.text_faint };
        let g = ui.painter().layout_no_wrap(
            tab.label().to_string(),
            egui::FontId::proportional(11.8),
            fg,
        );
        let icon_s = 11.0;
        let total_w = icon_s + 6.0 + g.size().x;
        let start_x = rect.center().x - total_w * 0.5;
        draw_icon(
            ui.painter(),
            tab.icon(),
            egui::pos2(start_x + icon_s * 0.5, rect.center().y),
            icon_s,
            icon_col,
        );
        ui.painter().galley(
            egui::pos2(start_x + icon_s + 6.0, rect.center().y - g.size().y * 0.5),
            g,
            fg,
        );
        if active {
            let line = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 18.0, rect.bottom() - 2.0),
                egui::pos2(rect.right() - 18.0, rect.bottom()),
            );
            ui.painter().rect_filled(line, 1.0_f32, p.accent_border);
        }
        if resp.has_focus() {
            draw_focus_ring(ui, rect.shrink2(egui::vec2(3.0, 3.0)), 4.0, p);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn mode_row(
    ui: &mut egui::Ui,
    icon: IconKind,
    title: &str,
    subtitle: &str,
    active: bool,
    destructive: bool,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::click());

    if ui.is_rect_visible(rect) {
        let fill = if active {
            p.row_active
        } else if resp.hovered() {
            p.row_hover
        } else {
            egui::Color32::TRANSPARENT
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            4.0_f32,
            fill,
            if active {
                egui::Stroke::new(1.0_f32, p.accent_border)
            } else {
                egui::Stroke::NONE
            },
            egui::StrokeKind::Inside,
        );

        if active {
            let ind = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 1.0, rect.top() + 8.0),
                egui::vec2(2.5, rect.height() - 16.0),
            );
            painter.rect_filled(ind, 1.5_f32, p.accent);
        }

        let icon_col = if active {
            p.accent
        } else if destructive && resp.hovered() {
            p.danger
        } else {
            p.text_muted
        };
        draw_icon(painter, icon, egui::pos2(rect.left() + 20.0, rect.center().y), 13.0, icon_col);

        let title_col = if destructive && resp.hovered() {
            p.danger
        } else {
            p.text
        };

        painter.text(
            egui::pos2(rect.left() + 38.0, rect.top() + 13.0),
            egui::Align2::LEFT_CENTER,
            title,
            egui::FontId::proportional(12.8),
            title_col,
        );
        painter.text(
            egui::pos2(rect.left() + 38.0, rect.top() + 27.5),
            egui::Align2::LEFT_CENTER,
            subtitle,
            egui::FontId::proportional(10.6),
            p.text_muted,
        );

        if resp.hovered() || resp.has_focus() || active {
            let cx = rect.right() - 13.0;
            let cy = rect.center().y;
            let col = if active || resp.has_focus() { p.accent } else { p.text_faint };
            painter.line_segment(
                [egui::pos2(cx - 2.5, cy - 3.5), egui::pos2(cx + 1.5, cy)],
                egui::Stroke::new(1.3_f32, col),
            );
            painter.line_segment(
                [egui::pos2(cx + 1.5, cy), egui::pos2(cx - 2.5, cy + 3.5)],
                egui::Stroke::new(1.3_f32, col),
            );
        }
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn flat_button_icon(
    ui: &mut egui::Ui,
    icon: IconKind,
    label: &str,
    height: f32,
    selected: bool,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            p.row_active
        } else if resp.hovered() {
            p.control_hover
        } else {
            p.control_bg
        };
        let border = if selected { p.accent_border } else { p.hairline };
        let fg = if selected { p.text } else { p.text_muted };
        let painter = ui.painter();
        painter.rect(
            rect,
            4.0_f32,
            fill,
            egui::Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        let g = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(11.3), fg);
        let icon_s = 11.5;
        let tw = icon_s + 6.0 + g.size().x;
        let sx = rect.center().x - tw * 0.5;
        draw_icon(
            painter,
            icon,
            egui::pos2(sx + icon_s * 0.5, rect.center().y),
            icon_s,
            if selected { p.accent } else { fg },
        );
        painter.galley(egui::pos2(sx + icon_s + 6.0, rect.center().y - g.size().y * 0.5), g, fg);
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[allow(dead_code)]
pub fn dot_pill_button(
    ui: &mut egui::Ui,
    dot: egui::Color32,
    label: &str,
    width: f32,
    height: f32,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() { p.control_hover } else { p.control_bg };
        let painter = ui.painter();
        painter.rect(
            rect,
            4.0_f32,
            fill,
            egui::Stroke::new(1.0_f32, p.hairline),
            egui::StrokeKind::Inside,
        );
        let g = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(11.0), p.text);
        let tw = 6.0 + 6.0 + g.size().x;
        let sx = rect.center().x - tw * 0.5;
        painter.circle_filled(egui::pos2(sx + 3.0, rect.center().y), 2.8, dot);
        painter.galley(egui::pos2(sx + 12.0, rect.center().y - g.size().y * 0.5), g, p.text);
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn flat_button_sized(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    height: f32,
    selected: bool,
    danger: bool,
    p: &Palette,
) -> egui::Response {
    flat_button_sized_enabled(ui, label, width, height, selected, danger, true, p)
}

pub fn flat_button_sized_enabled(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    height: f32,
    selected: bool,
    danger: bool,
    enabled: bool,
    p: &Palette,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    if ui.is_rect_visible(rect) {
        let fill = if !enabled {
            egui::Color32::TRANSPARENT
        } else if danger {
            if resp.hovered() || resp.has_focus() { p.danger_bg } else { p.control_bg }
        } else if selected {
            p.row_active
        } else if resp.hovered() {
            p.control_hover
        } else {
            p.control_bg
        };
        let border = if !enabled {
            p.hairline
        } else if danger && (resp.hovered() || resp.has_focus()) {
            p.danger
        } else if selected {
            p.accent_border
        } else {
            p.hairline
        };
        let fg = if !enabled {
            p.text_faint
        } else if danger && (resp.hovered() || resp.has_focus()) {
            p.danger
        } else if selected {
            p.text
        } else {
            p.text_muted
        };
        ui.painter().rect(
            rect,
            4.0_f32,
            fill,
            egui::Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.1),
            fg,
        );
        if enabled && resp.has_focus() {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub fn tiny_title_btn(
    ui: &mut egui::Ui,
    text: &str,
    tooltip: &str,
    is_close: bool,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() || resp.has_focus() {
            if is_close {
                egui::Color32::from_rgba_unmultiplied(196, 60, 68, 210)
            } else {
                p.control_hover
            }
        } else {
            egui::Color32::TRANSPARENT
        };
        let fg = if (resp.hovered() || resp.has_focus()) && is_close {
            egui::Color32::WHITE
        } else if resp.hovered() || resp.has_focus() {
            p.text
        } else {
            p.text_muted
        };
        ui.painter().rect_filled(rect, 4.0_f32, fill);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(12.0),
            fg,
        );
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn flat_checkbox(ui: &mut egui::Ui, checked: &mut bool, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    if keyboard_activated(ui, &resp) {
        *checked = !*checked;
    }
    if ui.is_rect_visible(rect) {
        let box_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(15.0, 15.0));
        let fill = if *checked {
            p.row_active
        } else if resp.hovered() {
            p.control_hover
        } else {
            p.input_bg
        };
        let border = if *checked || resp.has_focus() {
            p.accent_border
        } else {
            p.hairline
        };
        let painter = ui.painter();
        painter.rect(
            box_rect,
            3.0_f32,
            fill,
            egui::Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        if *checked {
            let c = box_rect.center();
            let st = egui::Stroke::new(1.8_f32, p.accent);
            painter.line_segment(
                [egui::pos2(c.x - 3.6, c.y + 0.1), egui::pos2(c.x - 1.0, c.y + 2.8)],
                st,
            );
            painter.line_segment(
                [egui::pos2(c.x - 1.0, c.y + 2.8), egui::pos2(c.x + 3.9, c.y - 2.9)],
                st,
            );
        }
        if resp.has_focus() {
            draw_focus_ring(ui, box_rect, 3.0, p);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(36.0, 18.0), egui::Sense::click());
    if keyboard_activated(ui, &resp) {
        *on = !*on;
    }
    if ui.is_rect_visible(rect) {
        let fill = if *on { p.accent_border } else { p.control_bg };
        let stroke = if *on { p.accent_border } else { p.hairline };
        ui.painter().rect(
            rect,
            9.0_f32,
            fill,
            egui::Stroke::new(1.0_f32, stroke),
            egui::StrokeKind::Inside,
        );
        let cx = if *on { rect.right() - 9.0 } else { rect.left() + 9.0 };
        let knob = if *on { egui::Color32::WHITE } else { p.text_muted };
        ui.painter().circle_filled(egui::pos2(cx, rect.center().y), 6.0, knob);
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 9.0, p);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Stitch-inspired ringed-thumb slider with full keyboard arrow snapping to `step`.
/// Returns `(response, changed_by_key)`.
pub fn slim_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    muted: bool,
    p: &Palette,
) -> (egui::Response, bool) {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::click_and_drag());
    let span = (max - min).max(1.0);
    let snap = step.max(1.0);
    let mut key_changed = false;

    if resp.clicked() || resp.dragged() {
        resp.request_focus();
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - (rect.left() + 7.0)) / (rect.width() - 14.0).max(1.0)).clamp(0.0, 1.0);
            let raw = min + t * span;
            *value = ((raw / snap).round() * snap).clamp(min, max);
        }
    }

    if resp.gained_focus() {
        ui.ctx().request_repaint();
    }
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        let prev = *value;
        ui.input_mut(|i| {
            let big = snap * 5.0; // Shift+Arrow jumps 5 steps (e.g. ±10% on volume)
            if i.consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowRight)
                || i.consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowUp)
            {
                *value = (((*value / snap).floor() * snap) + big).clamp(min, max);
            } else if i.consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowLeft)
                || i.consume_key(egui::Modifiers::SHIFT, egui::Key::ArrowDown)
            {
                *value = (((*value / snap).ceil() * snap) - big).clamp(min, max);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
            {
                *value = (((*value / snap).floor() + 1.0) * snap).clamp(min, max);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
            {
                *value = (((*value / snap).ceil() - 1.0) * snap).clamp(min, max);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Home) {
                *value = min;
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::End) {
                *value = max;
            }
        });
        if (*value - prev).abs() > f32::EPSILON {
            key_changed = true;
        }
    }

    if ui.is_rect_visible(rect) {
        let left = rect.left() + 7.0;
        let right = rect.right() - 7.0;
        let cy = rect.center().y;
        let t = ((*value - min) / span).clamp(0.0, 1.0);
        let tx = left + t * (right - left);

        let painter = ui.painter();
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(left, cy - 1.5), egui::pos2(right, cy + 1.5)),
            1.5_f32,
            p.hairline,
        );
        let col = if muted { p.dot_idle } else { p.accent_border };
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(left, cy - 1.5), egui::pos2(tx, cy + 1.5)),
            1.5_f32,
            col,
        );
        let r = if resp.dragged() {
            4.2
        } else if resp.hovered() || resp.has_focus() {
            6.2
        } else {
            5.4
        };
        painter.circle_filled(egui::pos2(tx, cy), r, p.thumb_ring);
        painter.circle_stroke(
            egui::pos2(tx, cy),
            r,
            egui::Stroke::new(2.0_f32, if muted { p.dot_idle } else { p.accent }),
        );
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), key_changed)
}

pub fn settings_list_row(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    p: &Palette,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    let row_h = if subtitle.is_empty() { 36.0 } else { 44.0 };
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let max_left = (ui.available_width() * 0.48).max(120.0);
            ui.allocate_ui_with_layout(
                egui::vec2(max_left, row_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.add_space(if subtitle.is_empty() { 10.0 } else { 6.5 });
                    ui.label(egui::RichText::new(title).size(12.0).color(p.text));
                    if !subtitle.is_empty() {
                        ui.add_space(0.5);
                        ui.label(egui::RichText::new(subtitle).size(9.9).color(p.text_muted));
                    }
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_control);
        },
    );
    hairline(ui, p);
}

pub fn compact_input(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    hint: &str,
    password: bool,
    p: &Palette,
) -> egui::Response {
    let mut prepared = egui::Frame::new()
        .fill(p.input_bg)
        .stroke(egui::Stroke::new(1.0_f32, p.hairline))
        .corner_radius(4.0_f32)
        .inner_margin(egui::Margin::symmetric(7, 4))
        .begin(ui);
    let inner = prepared.content_ui.add_sized(
        egui::vec2((width - 14.0).max(36.0), 15.0),
        egui::TextEdit::singleline(text)
            .frame(false)
            .password(password)
            .hint_text(egui::RichText::new(hint).size(10.3).color(p.text_faint))
            .font(egui::FontId::proportional(11.0))
            .text_color(p.text),
    );
    let focused = inner.has_focus() || inner.gained_focus();
    if focused {
        prepared.frame.stroke = egui::Stroke::new(1.0_f32, egui::Color32::TRANSPARENT);
    }
    let outer = prepared.end(ui);
    if focused {
        ui.painter().rect_stroke(
            outer.rect,
            4.0_f32,
            egui::Stroke::new(1.5_f32, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    inner
}

/// Interactive expand/collapse disclosure chevron for hierarchical process rows.
/// Supports mouse click, `Enter`/`Space` toggle, `ArrowRight` expand, and `ArrowLeft` collapse.
pub fn tree_disclosure_btn(
    ui: &mut egui::Ui,
    expanded: bool,
    p: &Palette,
) -> (egui::Response, TreeAction) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(16.0, 20.0), egui::Sense::click());
    if resp.gained_focus() {
        ui.ctx().request_repaint();
    }
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    let mut action = TreeAction::None;
    if resp.clicked() {
        action = TreeAction::Toggle;
    } else if resp.has_focus() {
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
            {
                action = TreeAction::Toggle;
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                action = TreeAction::Expand;
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                action = TreeAction::Collapse;
            }
        });
    }
    if ui.is_rect_visible(rect) {
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, 3.0_f32, p.control_hover);
        }
        let col = if resp.hovered() || resp.has_focus() || expanded {
            p.accent
        } else {
            p.text_muted
        };
        let c = rect.center();
        let st = egui::Stroke::new(1.3_f32, col);
        if expanded {
            // Down chevron ▾
            ui.painter().line_segment([egui::pos2(c.x - 3.2, c.y - 1.5), egui::pos2(c.x, c.y + 1.8)], st);
            ui.painter().line_segment([egui::pos2(c.x, c.y + 1.8), egui::pos2(c.x + 3.2, c.y - 1.5)], st);
        } else {
            // Right chevron ▸
            ui.painter().line_segment([egui::pos2(c.x - 1.5, c.y - 3.2), egui::pos2(c.x + 1.8, c.y)], st);
            ui.painter().line_segment([egui::pos2(c.x + 1.8, c.y), egui::pos2(c.x - 1.5, c.y + 3.2)], st);
        }
        if resp.has_focus() {
            draw_focus_ring(ui, rect, 3.0, p);
        }
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), action)
}

/// Optional metadata enabling the second full-width TDP / Power (W) row in Tasks.
pub struct TdpGraphMeta<'a> {
    pub source: &'a str,
    pub detail: &'a str,
    pub limit_watts: Option<f32>,
    pub unavailable_reason: Option<&'a str>,
}

fn draw_metric_chart(
    painter: &egui::Painter,
    outer: egui::Rect,
    label: &str,
    latest_text: &str,
    line_col: egui::Color32,
    pts: &[(f32, f32)],
    y_max: f32,
    unit: &str,
    ref_line: Option<f32>,
    empty_hint: &str,
    p: &Palette,
) {
    painter.rect(
        outer,
        4.0_f32,
        p.input_bg,
        egui::Stroke::new(1.0_f32, p.hairline),
        egui::StrokeKind::Inside,
    );

    let header_h = 17.0;
    let hy = outer.top() + header_h * 0.5 + 1.0;

    // Header: colored dot + metric name on left, live value on right
    painter.circle_filled(egui::pos2(outer.left() + 9.0, hy), 2.5, line_col);
    painter.text(
        egui::pos2(outer.left() + 15.0, hy),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(9.4),
        p.text_faint,
    );
    painter.text(
        egui::pos2(outer.right() - 7.0, hy),
        egui::Align2::RIGHT_CENTER,
        latest_text,
        egui::FontId::proportional(9.8),
        p.text,
    );

    // Y-axis gutter on the left for max / mid / 0 parameters
    let y_axis_w = 29.0;
    let plot = egui::Rect::from_min_max(
        egui::pos2(outer.left() + 5.0 + y_axis_w, outer.top() + header_h + 3.0),
        egui::pos2(outer.right() - 7.0, outer.bottom() - 13.0),
    );
    if plot.width() < 20.0 || plot.height() < 16.0 {
        return;
    }

    let safe_max = y_max.max(1.0);
    let mid_val = safe_max * 0.5;
    let fmt_tick = |v: f32| -> String {
        if v <= 0.0 {
            format!("0{unit}")
        } else if (v - v.round()).abs() < 0.05 {
            format!("{:.0}{unit}", v.round())
        } else {
            format!("{v:.1}{unit}")
        }
    };

    let grid_col = egui::Color32::from_rgba_unmultiplied(
        p.hairline.r(),
        p.hairline.g(),
        p.hairline.b(),
        p.hairline.a().min(120),
    );
    let y_font = egui::FontId::proportional(8.0);
    for (frac, val) in [(1.0_f32, safe_max), (0.5, mid_val), (0.0, 0.0)] {
        let y = plot.bottom() - frac * plot.height();
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            egui::Stroke::new(1.0_f32, grid_col),
        );
        painter.text(
            egui::pos2(plot.left() - 3.0, y),
            egui::Align2::RIGHT_CENTER,
            fmt_tick(val),
            y_font.clone(),
            p.text_faint,
        );
    }

    // Optional dashed reference line (e.g., CPU PL1 TDP limit)
    if let Some(lim) = ref_line
        && lim > 0.0
        && lim <= safe_max
    {
        let ly = plot.bottom() - (lim / safe_max) * plot.height();
        let ref_col = egui::Color32::from_rgba_unmultiplied(line_col.r(), line_col.g(), line_col.b(), 105);
        let mut x = plot.left();
        while x < plot.right() {
            let x2 = (x + 5.0).min(plot.right());
            painter.line_segment(
                [egui::pos2(x, ly), egui::pos2(x2, ly)],
                egui::Stroke::new(1.0_f32, ref_col),
            );
            x += 9.0;
        }
    }

    // Subtle vertical mid-window guide (-30s)
    let mid_x = plot.center().x;
    painter.line_segment(
        [egui::pos2(mid_x, plot.top()), egui::pos2(mid_x, plot.bottom())],
        egui::Stroke::new(1.0_f32, grid_col),
    );

    // X-axis labels
    let by = outer.bottom() - 6.0;
    let x_font = egui::FontId::proportional(8.2);
    painter.text(egui::pos2(plot.left(), by), egui::Align2::LEFT_CENTER, "-60s", x_font.clone(), p.text_faint);
    if plot.width() >= 180.0 {
        painter.text(egui::pos2(mid_x, by), egui::Align2::CENTER_CENTER, "-30s", x_font.clone(), p.text_faint);
    }
    painter.text(egui::pos2(plot.right(), by), egui::Align2::RIGHT_CENTER, "now", x_font, p.text_faint);

    if pts.is_empty() {
        painter.text(
            plot.center(),
            egui::Align2::CENTER_CENTER,
            empty_hint,
            egui::FontId::proportional(9.0),
            p.text_faint,
        );
        return;
    }

    let mapped: Vec<egui::Pos2> = pts
        .iter()
        .map(|&(x_norm, val)| {
            egui::pos2(
                plot.left() + x_norm * plot.width(),
                plot.bottom() - (val.clamp(0.0, safe_max) / safe_max) * plot.height(),
            )
        })
        .collect();

    if mapped.len() >= 2 {
        let fill = egui::Color32::from_rgba_unmultiplied(line_col.r(), line_col.g(), line_col.b(), 34);
        let mut mesh = egui::Mesh::default();
        for w in mapped.windows(2) {
            let p0 = w[0];
            let p1 = w[1];
            let b0 = egui::pos2(p0.x, plot.bottom());
            let b1 = egui::pos2(p1.x, plot.bottom());
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(p0, fill);
            mesh.colored_vertex(p1, fill);
            mesh.colored_vertex(b1, egui::Color32::TRANSPARENT);
            mesh.colored_vertex(b0, egui::Color32::TRANSPARENT);
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::line(mapped.clone(), egui::Stroke::new(1.4_f32, line_col)));
    }

    if let Some(&lp) = mapped.last() {
        painter.circle_filled(lp, 2.4, line_col);
    }
}

/// Side-by-side 60-second CPU and RAM charts with explicit Y-axis percentage labels.
pub fn usage_graph(
    ui: &mut egui::Ui,
    history: &UsageHistory,
    now_secs: f64,
    height: f32,
    p: &Palette,
) -> egui::Response {
    usage_graph_with_tdp(ui, history, now_secs, height, None, p)
}

/// Renders the 60-second CPU and RAM row, and when `tdp` is `Some(...)`, increases total height
/// and appends a dedicated full-width TDP / Power (W) row underneath.
pub fn usage_graph_with_tdp(
    ui: &mut egui::Ui,
    history: &UsageHistory,
    now_secs: f64,
    cpu_ram_height: f32,
    tdp: Option<TdpGraphMeta<'_>>,
    p: &Palette,
) -> egui::Response {
    let gap = 6.0;
    let tdp_h = 72.0;
    let total_h = if tdp.is_some() {
        cpu_ram_height + gap + tdp_h
    } else {
        cpu_ram_height
    };
    let (outer, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), total_h), egui::Sense::hover());
    if !ui.is_rect_visible(outer) {
        return resp;
    }

    let half_w = ((outer.width() - gap) * 0.5).max(80.0);
    let cpu_rect = egui::Rect::from_min_size(outer.min, egui::vec2(half_w, cpu_ram_height));
    let ram_rect = egui::Rect::from_min_size(
        egui::pos2(cpu_rect.right() + gap, outer.top()),
        egui::vec2(
            (outer.right() - (cpu_rect.right() + gap)).max(80.0),
            cpu_ram_height,
        ),
    );

    let cpu_latest = history
        .latest()
        .map(|s| format!("{:.1}%", s.cpu_pct))
        .unwrap_or_else(|| "—".to_string());
    let ram_latest = history
        .latest()
        .map(|s| format!("{:.1}%", s.ram_pct))
        .unwrap_or_else(|| "—".to_string());

    let raw_pts = history.normalized_points(now_secs);
    let cpu_pts: Vec<(f32, f32)> = raw_pts.iter().map(|&(x, c, _)| (x, c)).collect();
    let ram_pts: Vec<(f32, f32)> = raw_pts.iter().map(|&(x, _, r)| (x, r)).collect();

    let painter = ui.painter();
    draw_metric_chart(
        painter,
        cpu_rect,
        "CPU",
        &cpu_latest,
        p.accent,
        &cpu_pts,
        100.0,
        "%",
        None,
        "Sampling…",
        p,
    );
    draw_metric_chart(
        painter,
        ram_rect,
        "RAM",
        &ram_latest,
        p.dot_ok,
        &ram_pts,
        100.0,
        "%",
        None,
        "Sampling…",
        p,
    );

    if let Some(meta) = tdp {
        let tdp_rect = egui::Rect::from_min_size(
            egui::pos2(outer.left(), cpu_rect.bottom() + gap),
            egui::vec2(outer.width(), tdp_h),
        );
        let is_dark = p.text.r() > 128;
        let tdp_col = if is_dark {
            egui::Color32::from_rgb(217, 160, 91) // muted amber
        } else {
            egui::Color32::from_rgb(176, 118, 42)
        };
        let tdp_pts = history.tdp_points(now_secs);
        let y_max = tdp_y_axis_max(history.peak_tdp(), meta.limit_watts);
        let title = if meta.source.is_empty() {
            "TDP".to_string()
        } else if meta.detail.is_empty() {
            format!("TDP · {}", meta.source)
        } else {
            format!("TDP · {}  ({})", meta.source, meta.detail)
        };
        let latest_txt = match (history.latest_tdp(), meta.limit_watts) {
            (Some(w), Some(lim)) if lim > 0.0 => format!("{w:.1}W / {lim:.0}W"),
            (Some(w), _) => format!("{w:.1} W"),
            (None, Some(lim)) if lim > 0.0 => format!("PL1 {lim:.0}W"),
            (None, _) => "—".to_string(),
        };
        let empty_hint = match meta.unavailable_reason {
            Some("rapl-permission") => {
                "RAPL read blocked — chmod a+r /sys/class/powercap/intel-rapl:0/energy_uj"
            }
            Some("no-sensor") => "No power sensor available on this host",
            _ => "Sampling…",
        };
        draw_metric_chart(
            painter,
            tdp_rect,
            &title,
            &latest_txt,
            tdp_col,
            &tdp_pts,
            y_max,
            "W",
            meta.limit_watts,
            empty_hint,
            p,
        );
    }
    resp
}

pub struct TaskColumns {
    pub x_pid: f32,
    pub x_cpu: f32,
    pub x_ram: f32,
    pub x_rampct: Option<f32>,
    pub name_chars: usize,
}

/// Configures a sleek, floating overlay scrollbar matching the flat DeskKeep palette.
pub fn apply_slim_scroll_style(ui: &mut egui::Ui, p: &Palette) {
    let scroll = &mut ui.style_mut().spacing.scroll;
    scroll.floating = true;
    scroll.bar_width = 5.0;
    scroll.floating_width = 5.0;
    scroll.floating_allocated_width = 0.0;
    scroll.handle_min_length = 28.0;
    scroll.bar_inner_margin = 2.0;
    scroll.bar_outer_margin = 1.0;
    scroll.foreground_color = false;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.14;
    scroll.interact_background_opacity = 0.22;
    scroll.dormant_handle_opacity = 0.35;
    scroll.active_handle_opacity = 0.65;
    scroll.interact_handle_opacity = 0.90;

    let v = &mut ui.style_mut().visuals;
    v.widgets.inactive.bg_fill = p.text_faint;
    v.widgets.hovered.bg_fill = p.text_muted;
    v.widgets.active.bg_fill = p.accent;
}

/// Right-anchors numeric columns so resizing wider expands the `PROCESS` name column.
pub fn task_columns(width: f32, show_ram_pct: bool) -> TaskColumns {
    let w = width.max(416.0);
    let act_reserve = 106.0; // Leaves comfortable spacing between Kill button and floating scrollbar
    let right_edge = w - act_reserve;
    if show_ram_pct {
        let x_rampct = right_edge - 30.0;
        let x_ram = x_rampct - 44.0;
        let x_cpu = x_ram - 42.0;
        let x_pid = x_cpu - 44.0;
        let name_chars = (((x_pid - 26.0) / 6.2).floor() as usize).max(14);
        TaskColumns {
            x_pid,
            x_cpu,
            x_ram,
            x_rampct: Some(x_rampct),
            name_chars,
        }
    } else {
        let x_ram = right_edge - 36.0;
        let x_cpu = x_ram - 50.0;
        let x_pid = x_cpu - 48.0;
        let name_chars = (((x_pid - 26.0) / 6.2).floor() as usize).max(18);
        TaskColumns {
            x_pid,
            x_cpu,
            x_ram,
            x_rampct: None,
            name_chars,
        }
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Custom flat themed dropdown matching DeskKeep's visual tokens with an opaque elevated
/// popup menu, right-aligned muted detail text, active indicator bar, and keyboard nav.
///
/// Each item in `options` is `(value, primary_label, secondary_detail)`.
/// Returns `Some(new_value)` when the user selects a different option.
pub fn styled_dropdown(
    ui: &mut egui::Ui,
    id_salt: &str,
    selected_value: &str,
    closed_label: &str,
    options: &[(String, String, String)],
    width: f32,
    p: &Palette,
) -> Option<String> {
    let id = ui.make_persistent_id(id_salt);
    let mut is_open = ui.memory(|m| m.data.get_temp::<bool>(id).unwrap_or(false));
    let mut picked: Option<String> = None;

    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 23.0), egui::Sense::click());
    let clicked_toggle = keyboard_activated(ui, &resp);
    if clicked_toggle {
        is_open = !is_open;
    }

    // Trigger button styled to match `flat_button_sized`
    if ui.is_rect_visible(rect) {
        let fill = if is_open {
            p.row_active
        } else if resp.hovered() {
            p.control_hover
        } else {
            p.control_bg
        };
        let border = if is_open || resp.has_focus() {
            p.accent_border
        } else {
            p.hairline
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            4.0_f32,
            fill,
            egui::Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        let fg = if is_open { p.accent } else { p.text };
        painter.text(
            egui::pos2(rect.left() + 9.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            truncate_chars(closed_label, 10),
            egui::FontId::proportional(11.0),
            fg,
        );
        // Crisp custom chevron (flips upward when open)
        let cx = rect.right() - 12.0;
        let cy = rect.center().y;
        let dir = if is_open { -1.0_f32 } else { 1.0_f32 };
        let ch_stroke = egui::Stroke::new(1.3_f32, if is_open { p.accent } else { p.text_muted });
        painter.line_segment(
            [egui::pos2(cx - 3.2, cy - 1.5 * dir), egui::pos2(cx, cy + 1.7 * dir)],
            ch_stroke,
        );
        painter.line_segment(
            [egui::pos2(cx, cy + 1.7 * dir), egui::pos2(cx + 3.2, cy - 1.5 * dir)],
            ch_stroke,
        );
        if resp.has_focus() && !is_open {
            draw_focus_ring(ui, rect, 4.0, p);
        }
    }

    if is_open && !options.is_empty() {
        let is_dark = p.text.r() > 128;
        let menu_bg = if is_dark {
            egui::Color32::from_rgb(31, 34, 38)
        } else {
            egui::Color32::from_rgb(248, 248, 251)
        };
        let menu_border = if is_dark {
            egui::Color32::from_rgb(56, 61, 69)
        } else {
            egui::Color32::from_rgb(206, 210, 218)
        };
        let shadow_col = if is_dark {
            egui::Color32::from_black_alpha(135)
        } else {
            egui::Color32::from_black_alpha(42)
        };

        let row_h = 26.0_f32;
        let pad_x = 5.0_f32;
        let pad_y = 5.0_f32;
        let menu_w = 178.0_f32.max(width);
        let menu_h = (options.len() as f32) * row_h + pad_y * 2.0;

        // Flush right-aligned below trigger; flip above if clipped by viewport bottom
        let screen = ui.ctx().screen_rect();
        let x = (rect.right() - menu_w).max(screen.left() + 8.0);
        let y = if rect.bottom() + 4.0 + menu_h <= screen.bottom() - 6.0 {
            rect.bottom() + 4.0
        } else {
            (rect.top() - 4.0 - menu_h).max(screen.top() + 8.0)
        };
        let popup_pos = egui::pos2(x, y);

        let area_resp = egui::Area::new(id.with("popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(popup_pos)
            .show(ui.ctx(), |ui| {
                let frame = egui::Frame::NONE
                    .fill(menu_bg)
                    .stroke(egui::Stroke::new(1.0_f32, menu_border))
                    .corner_radius(6.0_f32)
                    .inner_margin(egui::Margin::symmetric(pad_x as i8, pad_y as i8))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: shadow_col,
                    });
                frame.show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let inner_w = menu_w - pad_x * 2.0;
                    for (val, primary, detail) in options {
                        let is_sel = val == selected_value;
                        let (rrect, rresp) = ui.allocate_exact_size(
                            egui::vec2(inner_w, row_h),
                            egui::Sense::click(),
                        );
                        if ui.is_rect_visible(rrect) {
                            let rp = ui.painter();
                            if is_sel {
                                rp.rect_filled(rrect, 4.0_f32, p.row_active);
                                // Subtle left accent bar matching DeskKeep's active state
                                let bar = egui::Rect::from_min_max(
                                    egui::pos2(rrect.left() + 2.0, rrect.top() + 6.0),
                                    egui::pos2(rrect.left() + 4.5, rrect.bottom() - 6.0),
                                );
                                rp.rect_filled(bar, 1.2_f32, p.accent);
                            } else if rresp.hovered() {
                                rp.rect_filled(rrect, 4.0_f32, p.row_hover);
                            }
                            let left_pad = if is_sel { 11.0 } else { 9.0 };
                            rp.text(
                                egui::pos2(rrect.left() + left_pad, rrect.center().y),
                                egui::Align2::LEFT_CENTER,
                                primary,
                                egui::FontId::proportional(11.3),
                                if is_sel { p.accent } else { p.text },
                            );
                            if !detail.is_empty() {
                                rp.text(
                                    egui::pos2(rrect.right() - 9.0, rrect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    detail,
                                    egui::FontId::proportional(10.6),
                                    if is_sel { p.text_muted } else { p.text_faint },
                                );
                            }
                        }
                        if rresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            picked = Some(val.clone());
                            is_open = false;
                        }
                    }
                });
            });

        // Close on Escape or click outside both trigger and popup
        let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let clicked_outside = !clicked_toggle
            && ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|pos| !area_resp.response.rect.contains(pos) && !rect.contains(pos))
            });
        if esc || clicked_outside {
            is_open = false;
        }
    }

    ui.memory_mut(|m| m.data.insert_temp(id, is_open));
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    picked
}
