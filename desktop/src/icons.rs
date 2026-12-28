//! 線條圖示。直接用畫筆畫，任何縮放比例都清楚，也不必附圖檔。

use crate::theme;
use eframe::egui::{
    pos2, vec2, Color32, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    /// 回到開頭。
    Start,
    Undo,
    Redo,
    /// 從播放位置切成兩段。
    Split,
    Trash,
    /// 吸附。
    Magnet,
    Sound,
    Muted,
    Music,
    /// 節拍器：照片跟著這一軌的拍子。
    Beat,
    Text,
    /// 主畫面。
    Film,
    /// 子畫面。
    Inset,
    /// 效果。
    Sparkle,
    /// 畫面大小。
    Crop,
    Scissors,
    Plus,
    Minus,
    /// 顯示整條時間軸。
    Fit,
    Gear,
}

/// 以 24×24 的格子描述，再等比放大到實際大小。
struct Pen<'a> {
    painter: &'a Painter,
    corner: Pos2,
    scale: f32,
    color: Color32,
}

impl Pen<'_> {
    fn at(&self, (x, y): (f32, f32)) -> Pos2 {
        self.corner + vec2(x, y) * self.scale
    }

    fn stroke(&self) -> Stroke {
        Stroke::new((1.7 * self.scale).max(1.1), self.color)
    }

    fn line(&self, points: &[(f32, f32)]) {
        self.painter.add(Shape::line(points.iter().map(|&point| self.at(point)).collect(), self.stroke()));
    }

    fn closed(&self, points: &[(f32, f32)]) {
        self.painter.add(Shape::closed_line(points.iter().map(|&point| self.at(point)).collect(), self.stroke()));
    }

    /// 實心的凸多邊形。
    fn filled(&self, points: &[(f32, f32)]) {
        let points = points.iter().map(|&point| self.at(point)).collect();
        self.painter.add(Shape::convex_polygon(points, self.color, Stroke::NONE));
    }

    fn frame(&self, corner: (f32, f32), size: (f32, f32)) {
        let area = Rect::from_min_size(self.at(corner), vec2(size.0, size.1) * self.scale);
        self.painter.rect_stroke(area, 2.0 * self.scale, self.stroke(), StrokeKind::Middle);
    }

    fn circle(&self, center: (f32, f32), radius: f32) {
        self.painter.circle_stroke(self.at(center), radius * self.scale, self.stroke());
    }

    fn dot(&self, center: (f32, f32), radius: f32) {
        self.painter.circle_filled(self.at(center), radius * self.scale, self.color);
    }

    /// 從 from 度順時針畫到 to 度；0 度在右邊。
    fn arc(&self, center: (f32, f32), radius: f32, from: f32, to: f32) {
        let point = |step: i32| {
            let angle = (from + (to - from) * step as f32 / 16.0).to_radians();
            (center.0 + radius * angle.cos(), center.1 + radius * angle.sin())
        };
        self.line(&(0..=16).map(point).collect::<Vec<_>>());
    }
}

impl Icon {
    /// 畫在 area 正中央，邊長取寬高較短的一邊。
    pub fn paint(self, painter: &Painter, area: Rect, color: Color32) {
        let side = area.width().min(area.height());
        let corner = area.center() - Vec2::splat(side / 2.0);
        let pen = Pen { painter, corner, scale: side / 24.0, color };
        match self {
            Self::Play => pen.filled(&[(8.0, 4.5), (20.0, 12.0), (8.0, 19.5)]),
            Self::Pause => {
                pen.filled(&[(6.5, 5.0), (10.0, 5.0), (10.0, 19.0), (6.5, 19.0)]);
                pen.filled(&[(14.0, 5.0), (17.5, 5.0), (17.5, 19.0), (14.0, 19.0)]);
            }
            Self::Stop => pen.filled(&[(6.5, 6.5), (17.5, 6.5), (17.5, 17.5), (6.5, 17.5)]),
            Self::Start => {
                pen.filled(&[(19.0, 5.0), (19.0, 19.0), (9.0, 12.0)]);
                pen.line(&[(6.5, 5.0), (6.5, 19.0)]);
            }
            Self::Undo | Self::Redo => {
                let flip = |points: &[(f32, f32)]| -> Vec<(f32, f32)> {
                    let turned = |&(x, y): &(f32, f32)| if self == Self::Redo { (24.0 - x, y) } else { (x, y) };
                    points.iter().map(turned).collect()
                };
                pen.line(&flip(&[(8.5, 4.5), (4.0, 9.0), (8.5, 13.5)]));
                let bend = (0..=12).map(|step| {
                    let angle = (-90.0 + 15.0 * step as f32).to_radians();
                    (14.5 + 5.25 * angle.cos(), 14.25 + 5.25 * angle.sin())
                });
                pen.line(&flip(&[(4.0, 9.0)].into_iter().chain(bend).chain([(9.0, 19.5)]).collect::<Vec<_>>()));
            }
            Self::Split => {
                pen.line(&[(8.5, 6.0), (4.0, 6.0), (4.0, 18.0), (8.5, 18.0)]);
                pen.line(&[(15.5, 6.0), (20.0, 6.0), (20.0, 18.0), (15.5, 18.0)]);
                pen.line(&[(12.0, 3.0), (12.0, 21.0)]);
            }
            Self::Trash => {
                pen.line(&[(4.5, 7.0), (19.5, 7.0)]);
                pen.line(&[(9.0, 7.0), (9.0, 4.0), (15.0, 4.0), (15.0, 7.0)]);
                pen.line(&[(6.5, 7.0), (7.5, 20.0), (16.5, 20.0), (17.5, 7.0)]);
                pen.line(&[(10.3, 10.5), (10.6, 16.5)]);
                pen.line(&[(13.7, 10.5), (13.4, 16.5)]);
            }
            Self::Magnet => {
                pen.line(&[(5.0, 12.0), (5.0, 4.0), (9.0, 4.0), (9.0, 12.0)]);
                pen.line(&[(15.0, 12.0), (15.0, 4.0), (19.0, 4.0), (19.0, 12.0)]);
                pen.arc((12.0, 12.0), 7.0, 0.0, 180.0);
                pen.arc((12.0, 12.0), 3.0, 0.0, 180.0);
                pen.line(&[(5.0, 8.0), (9.0, 8.0)]);
                pen.line(&[(15.0, 8.0), (19.0, 8.0)]);
            }
            Self::Sound | Self::Muted => {
                pen.closed(&[(3.5, 9.5), (7.0, 9.5), (11.5, 5.5), (11.5, 18.5), (7.0, 14.5), (3.5, 14.5)]);
                if self == Self::Sound {
                    pen.arc((11.5, 12.0), 4.0, -45.0, 45.0);
                    pen.arc((11.5, 12.0), 8.0, -45.0, 45.0);
                } else {
                    pen.line(&[(15.0, 9.0), (21.0, 15.0)]);
                    pen.line(&[(21.0, 9.0), (15.0, 15.0)]);
                }
            }
            Self::Music => {
                pen.dot((7.0, 17.5), 3.0);
                pen.dot((17.0, 15.5), 3.0);
                pen.line(&[(9.3, 17.5), (9.3, 6.0), (19.3, 4.0), (19.3, 15.5)]);
                pen.line(&[(9.3, 9.0), (19.3, 7.0)]);
            }
            Self::Beat => {
                pen.closed(&[(9.0, 3.5), (15.0, 3.5), (19.0, 20.0), (5.0, 20.0)]);
                pen.line(&[(6.2, 15.0), (17.8, 15.0)]);
                pen.line(&[(12.0, 15.0), (18.5, 5.5)]);
            }
            Self::Text => {
                pen.line(&[(5.0, 8.5), (5.0, 5.5), (19.0, 5.5), (19.0, 8.5)]);
                pen.line(&[(12.0, 5.5), (12.0, 19.0)]);
                pen.line(&[(9.0, 19.0), (15.0, 19.0)]);
            }
            Self::Film => {
                pen.frame((3.5, 5.0), (17.0, 14.0));
                for x in [7.5, 16.5] {
                    pen.line(&[(x, 5.0), (x, 19.0)]);
                }
                for y in [9.7, 14.3] {
                    pen.line(&[(3.5, y), (7.5, y)]);
                    pen.line(&[(16.5, y), (20.5, y)]);
                }
            }
            Self::Inset => {
                pen.frame((3.5, 5.0), (17.0, 14.0));
                pen.filled(&[(11.5, 11.5), (18.0, 11.5), (18.0, 16.5), (11.5, 16.5)]);
            }
            Self::Sparkle => {
                pen.closed(&[
                    (10.5, 4.0),
                    (12.3, 11.2),
                    (19.5, 13.0),
                    (12.3, 14.8),
                    (10.5, 22.0),
                    (8.7, 14.8),
                    (1.5, 13.0),
                    (8.7, 11.2),
                ]);
                pen.line(&[(19.0, 2.5), (19.0, 8.0)]);
                pen.line(&[(16.25, 5.25), (21.75, 5.25)]);
            }
            Self::Crop => {
                pen.line(&[(7.0, 2.5), (7.0, 17.0), (21.5, 17.0)]);
                pen.line(&[(2.5, 7.0), (17.0, 7.0), (17.0, 21.5)]);
            }
            Self::Scissors => {
                pen.circle((6.5, 17.5), 2.7);
                pen.circle((17.5, 17.5), 2.7);
                pen.line(&[(8.2, 15.3), (17.0, 3.5)]);
                pen.line(&[(15.8, 15.3), (7.0, 3.5)]);
            }
            Self::Plus => {
                pen.line(&[(12.0, 5.0), (12.0, 19.0)]);
                pen.line(&[(5.0, 12.0), (19.0, 12.0)]);
            }
            Self::Minus => pen.line(&[(5.0, 12.0), (19.0, 12.0)]),
            Self::Fit => {
                pen.line(&[(3.5, 5.0), (3.5, 19.0)]);
                pen.line(&[(20.5, 5.0), (20.5, 19.0)]);
                pen.line(&[(7.0, 12.0), (17.0, 12.0)]);
                pen.line(&[(10.0, 9.0), (7.0, 12.0), (10.0, 15.0)]);
                pen.line(&[(14.0, 9.0), (17.0, 12.0), (14.0, 15.0)]);
            }
            Self::Gear => {
                pen.circle((12.0, 12.0), 6.2);
                pen.circle((12.0, 12.0), 2.4);
                for step in 0..8 {
                    let angle = (step as f32 * 45.0).to_radians();
                    let on = |radius: f32| (12.0 + radius * angle.cos(), 12.0 + radius * angle.sin());
                    pen.line(&[on(6.2), on(9.3)]);
                }
            }
        }
    }
}

/// 只有圖示的按鈕。label 是給報讀軟體唸的名稱。
pub fn button(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> Response {
    draw(ui, icon, label, enabled, false, 28.0)
}

/// 大一號的，給播放這類最常按的動作。
pub fn large(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> Response {
    draw(ui, icon, label, enabled, false, 34.0)
}

/// 按一下打開、再按一下關閉。
pub fn toggle(ui: &mut Ui, icon: Icon, label: &str, on: &mut bool) -> Response {
    let response = draw(ui, icon, label, true, *on, 28.0);
    if response.clicked() {
        *on = !*on;
    }
    response
}

fn draw(ui: &mut Ui, icon: Icon, label: &str, enabled: bool, on: bool, side: f32) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (area, response) = ui.allocate_exact_size(Vec2::splat(side), sense);
    response.widget_info(|| {
        if on {
            WidgetInfo::selected(Role::Button, enabled, on, label)
        } else {
            WidgetInfo::labeled(Role::Button, enabled, label)
        }
    });
    let hovered = enabled && (response.hovered() || response.has_focus());
    if on || hovered {
        ui.painter().rect_filled(area, 6.0, if on { theme::HOVER } else { theme::RAISED });
    }
    let color = match (enabled, on) {
        (false, _) => theme::WEAK.gamma_multiply(0.45),
        (true, true) => theme::YELLOW,
        (true, false) if hovered => Color32::WHITE,
        _ => theme::TEXT,
    };
    icon.paint(ui.painter(), area.shrink(side * 0.19), color);
    response
}

/// 游標指著的地方是不是在圖示上；時間軸自己畫的小按鈕用。
pub fn small(ui: &Ui, area: Rect, id: impl std::hash::Hash + std::fmt::Debug, icon: Icon, label: &str, color: Color32) -> Response {
    let response = ui.interact(area, ui.scope_id().with(id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if response.hovered() {
        ui.painter().rect_filled(area, 4.0, theme::HOVER);
    }
    icon.paint(ui.painter(), area.shrink(3.0), if response.hovered() { Color32::WHITE } else { color });
    response
}

/// 圖示放在文字前面的位置，回傳文字該從哪裡開始。
pub fn lead(painter: &Painter, area: Rect, icon: Icon, color: Color32) -> Pos2 {
    let side = area.height().min(18.0);
    icon.paint(painter, Rect::from_center_size(pos2(area.left() + side / 2.0, area.center().y), Vec2::splat(side)), color);
    pos2(area.left() + side + 6.0, area.center().y)
}
