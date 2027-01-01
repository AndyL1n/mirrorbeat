//! 右邊的屬性面板。選了什麼片段就顯示它的設定，也可以從上方的分頁切換到整支影片的設定。

use super::{layout::fold, viewer::{is_reduced, percent}, App, Pick};
use crate::{
    icons::Icon,
    model::{Document, Item, Plan, Song, MIN_SIDE},
    settings::Settings,
    theme,
    trim::clock,
};
use eframe::egui::{
    self, vec2, Align2, Color32, FontId, Response, RichText, Role, ScrollArea, Sense, TextStyle, Ui, WidgetInfo,
};
use mirrorbeat::{
    alignment::{Circle, Fill, Size},
    fx::{Transition, Trigger},
    overlay::Style,
    photo::TimeSource,
    project::{Footage, Setup, Shot, MAX_HOLD, MAX_VOLUME},
    score::SHORTEST,
};
use std::{
    collections::{BTreeSet, HashMap},
    ops::RangeInclusive,
};

const PRESETS: [(u32, u32, &str); 6] = [
    (1080, 1920, "直式"),
    (1440, 2560, "2K 直式"),
    (1920, 1080, "橫式"),
    (1080, 1080, "方形"),
    (720, 1280, "直式"),
    (2160, 3840, "4K 直式"),
];

/// 單獨改了一段的長度時告訴使用者。
pub(super) const PINNED: &str = "已取消「鋪滿整首」，其他片段維持現在的長度";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Clip,
    Music,
    Text,
    Effects,
    Picture,
}

const TABS: [(Tab, Icon, &str); 5] = [
    (Tab::Clip, Icon::Scissors, "剪輯"),
    (Tab::Music, Icon::Music, "音樂"),
    (Tab::Text, Icon::Text, "文字"),
    (Tab::Effects, Icon::Sparkle, "效果"),
    (Tab::Picture, Icon::Crop, "畫面"),
];

pub(super) fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).strong());
        ui.add_space(2.0);
        content(ui);
    });
    ui.add_space(4.0);
}

/// 欄位前面的名稱。放不下時連同 width 寬的欄位一起換行，名稱才不會落單在上一行的尾端。
fn title(ui: &mut Ui, text: &str, width: f32) -> egui::Id {
    let font = TextStyle::Body.resolve(ui.style());
    let size = ui.painter().layout_no_wrap(text.into(), font, Color32::WHITE).size();
    if ui.layout().main_wrap() && ui.available_size_before_wrap().x < size.x + width + ui.spacing().item_spacing.x {
        ui.end_row();
    }
    ui.label(text).id
}

fn number<Num: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut Num,
    range: RangeInclusive<Num>,
    speed: f64,
    suffix: &str,
) -> Response {
    let label = title(ui, label, 64.0);
    ui.add(egui::DragValue::new(value).range(range).speed(speed).suffix(suffix)).labelled_by(label)
}

/// 以百分比顯示的比例，1 是 100%。
fn share(ui: &mut Ui, label: &str, value: &mut f64, range: RangeInclusive<f64>, hint: &str) -> bool {
    let mut percent = *value * 100.0;
    let range = range.start() * 100.0..=range.end() * 100.0;
    let changed = number(ui, label, &mut percent, range, 0.2, " %").on_hover_text(hint).changed();
    if changed {
        *value = percent / 100.0;
    }
    changed
}

/// 秒數欄位；0 顯示成 zero。
fn seconds_field<'a>(value: &'a mut f64, zero: &'static str) -> egui::DragValue<'a> {
    let show = move |value: f64, _| if value == 0.0 { zero.into() } else { format!("{value:.2} 秒") };
    let read = |text: &str| text.trim().trim_end_matches('秒').trim().parse().ok();
    egui::DragValue::new(value).speed(0.02).custom_formatter(show).custom_parser(read)
}

fn style_rows(ui: &mut Ui, id: &str, style: &mut Style, fonts: &mut Option<Vec<String>>) {
    ui.horizontal_wrapped(|ui| {
        number(ui, "大小", &mut style.size, 1.0..=40.0, 0.05, " %")
            .on_hover_text("以畫面短邊的百分比計算，換解析度時比例不變");
        ui.color_edit_button_srgb(&mut style.color).on_hover_text("文字顏色");
        ui.checkbox(&mut style.bold, "粗體");
    });
    ui.horizontal_wrapped(|ui| {
        let label = if style.font.is_empty() { "系統字型" } else { &style.font }.to_owned();
        let title = title(ui, "字型", 156.0);
        let menu = egui::ComboBox::from_id_salt(("font", id)).selected_text(label).width(150.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut style.font, String::new(), "系統字型");
            for name in fonts.get_or_insert_with(mirrorbeat::text::families) {
                ui.selectable_value(&mut style.font, name.clone(), name.as_str());
            }
        });
        menu.response.labelled_by(title);
    });
    ui.horizontal_wrapped(|ui| {
        share(ui, "X", &mut style.x, 0.0..=1.0, "文字中心的水平位置，50% 是正中央");
        share(ui, "Y", &mut style.y, 0.0..=1.0, "文字中心的垂直位置，50% 是正中央");
    });
}

/// 自訂的秒數能有多長：影片只到播完為止。
fn limit(shot: &Shot, seconds: f64) -> f64 {
    let longest = shot.footage.map_or(3600.0, |footage| footage.rest());
    seconds.min(longest).max(SHORTEST)
}

/// 從影片的第幾秒開始放。回傳有沒有改。
fn start_row(ui: &mut Ui, footage: &mut Footage) -> bool {
    let row = ui.horizontal_wrapped(|ui| {
        let title = title(ui, "從影片的", 70.0);
        let latest = (footage.length - SHORTEST).max(0.0);
        let field = seconds_field(&mut footage.start, "開頭").range(0.0..=latest);
        let field = ui.add(field).labelled_by(title).on_hover_text("從影片的第幾秒開始放");
        ui.weak(format!("整支 {}", clock(footage.length)));
        field.changed()
    });
    row.inner
}

/// 影片素材的原聲音量。回傳有沒有改。
fn own_sound(ui: &mut Ui, footage: &mut Footage) -> bool {
    let mut on = !footage.mute;
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        if ui.checkbox(&mut on, "播放影片原本的聲音").changed() {
            footage.mute = !on;
            changed = true;
        }
        if on {
            changed |= share(ui, "音量", &mut footage.volume, 0.0..=MAX_VOLUME, "100% 是原本的音量");
        }
    });
    changed
}

impl App {
    /// 選了別的片段，就換到有它的設定的那一頁。
    pub(super) fn follow_pick(&mut self) {
        self.tab = match self.pick {
            Some(Pick::Layer(_)) => Tab::Clip,
            Some(Pick::Sound(_)) => Tab::Music,
            Some(Pick::Title(_)) => Tab::Text,
            None if matches!(self.tab, Tab::Music | Tab::Text) => Tab::Clip,
            None => self.tab, // 正在調整效果或畫面，換一張照片看不必跳走。
        };
    }

    pub(super) fn inspector(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        self.tabs(ui);
        ui.separator();
        ScrollArea::vertical().id_salt(self.tab as u8).auto_shrink(false).show(ui, |ui| match self.tab {
            Tab::Clip => self.clip_page(ui),
            Tab::Music => self.music_page(ui, frame),
            Tab::Text => self.text_page(ui),
            Tab::Effects => self.effects_page(ui),
            Tab::Picture => self.picture_page(ui),
        });
    }

    fn tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let width = ((ui.available_width() - 34.0) / TABS.len() as f32 - 2.0).clamp(38.0, 76.0);
            for (tab, icon, name) in TABS {
                let (area, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
                let on = self.tab == tab;
                response.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, name));
                if on || response.hovered() {
                    ui.painter().rect_filled(area, 6.0, if on { theme::HOVER } else { theme::RAISED });
                }
                let color = if on { theme::CORAL } else { theme::WEAK };
                let picture = egui::Rect::from_center_size(area.center() - vec2(0.0, 8.0), vec2(20.0, 20.0));
                icon.paint(ui.painter(), picture, color);
                let color = if on { Color32::WHITE } else { theme::WEAK };
                let bottom = area.center_bottom() - vec2(0.0, 4.0);
                ui.painter().text(bottom, Align2::CENTER_BOTTOM, name, FontId::proportional(12.0), color);
                if response.clicked() {
                    self.tab = tab;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if fold(ui, "»", "收起屬性面板", "Ctrl+I") {
                    self.toggle_inspector();
                }
            });
        });
    }

    // ------------------------------------------------------------ 剪輯

    fn clip_page(&mut self, ui: &mut Ui) {
        if let Some(Pick::Layer(id)) = self.pick {
            return self.cover_section(ui, id);
        }
        if self.document.items.is_empty() {
            ui.weak("把照片或影片拖進視窗就會排到主畫面上。選了片段之後，在這裡調整它的長度與位置。");
            return;
        }
        // 兩個區塊說的要是同一個片段。
        let Some(index) = self.shown() else {
            ui.weak("還沒有選取片段。點一下時間軸或左邊清單上的片段，就能在這裡調整。");
            return;
        };
        self.shot_section(ui, index);
        self.subject_section(ui, index);
    }

    /// 面板顯示的主畫面片段：選了好幾個時是目前這個；目前這個沒有選到就是選取的第一個。
    fn shown(&self) -> Option<usize> {
        let index = if self.selected.contains(&self.current) { self.current } else { *self.selected.first()? };
        (index < self.document.items.len()).then_some(index)
    }

    /// 單獨改一段的長度之前呼叫：取消「鋪滿整首」，其他片段才不會跟著變。
    pub(super) fn pin_lengths(&mut self, plan: &Plan) {
        if self.document.fix_holds(plan) {
            self.say(PINNED);
        }
    }

    /// 主畫面選取的片段。
    fn shot_section(&mut self, ui: &mut Ui, index: usize) {
        let plan = self.plan();
        let count = self.selected.len();
        let first = self.document.items[index].clone();
        let name = if count > 1 { format!("選取的 {count} 個片段") } else { first.media.name.clone() };
        section(ui, &name, |ui| {
            if let Some((span, used)) = plan.span(index).filter(|_| count == 1) {
                let when = format!("{} → {}（{:.2} 秒）", clock(span.start), clock(span.end), span.end - span.start);
                ui.weak(if used { when } else { "音樂不夠長，這個片段不會輸出".into() });
            }
            ui.horizontal_wrapped(|ui| self.length_row(ui, &plan, index, &first.shot));
            ui.horizontal_wrapped(|ui| {
                let mut skip = first.shot.skip;
                let hint = "暫時排除，不會出現在影片裡，但素材和定位都留著";
                if ui.checkbox(&mut skip, "不輸出").on_hover_text(hint).changed() {
                    self.edit_selected(|item| item.shot.skip = skip);
                }
                let mut whole = first.shot.whole;
                let hint = "原圖／未對齊：等比完整適配畫布，不套目標圓的位置與縮放。先按素材面板的「偵測圓鏡」，成功後才對齊";
                let switch = ui.add_enabled(!whole || first.shot.found.is_some(), egui::Checkbox::new(&mut whole, "整張放進畫面"));
                if switch.on_hover_text(hint).on_disabled_hover_text(hint).changed() {
                    self.edit_selected(|item| {
                        if whole || item.shot.found.is_some() {
                            item.shot.whole = whole;
                        }
                    });
                }
            });
            if let Some(mut footage) = first.shot.footage.filter(|_| count == 1) {
                let mut changed = start_row(ui, &mut footage);
                if first.media.video.as_ref().is_some_and(|video| video.sound) {
                    changed |= own_sound(ui, &mut footage);
                }
                if changed {
                    self.edit_selected(|item| {
                        item.shot.footage = Some(footage);
                        item.shot.seconds = item.shot.seconds.map(|seconds| limit(&item.shot, seconds));
                    });
                }
            }
        });
    }

    /// 片段停多久：幾拍或自訂的秒數。
    fn length_row(&mut self, ui: &mut Ui, plan: &Plan, index: usize, shot: &Shot) {
        let title = title(ui, "長度", 90.0);
        let Setup { uniform, fit, .. } = self.document.setup;
        let (video, fitted) = (shot.footage.is_some(), fit && !uniform && plan.score.follows);
        let place = plan.places().position(|(known, ..)| known == index);
        // 鋪滿時顯示分配到的拍數，才能從現在的長度開始調。
        let given = place.and_then(|place| plan.score.holds().get(place).copied()).filter(|_| fitted && !video);
        let mut hold = given.unwrap_or(shot.hold);
        let (plain, zero) = match (video, uniform) {
            (_, true) => ("預設拍數", "調到 0 就和其他片段等長"),
            (true, false) => ("放完為止", "調到 0 就放到影片播完為止"),
            (false, false) => ("預設拍數", "調到 0 就是跟著「每張幾拍」"),
        };
        let mut hint = format!("選取的片段各停幾拍；{zero}。");
        if video {
            hint += "\n影片不夠長時只能放到播完";
        }
        if fitted {
            hint += "\n改了之後會取消「鋪滿整首」，其他片段維持現在的長度";
        }
        let field = egui::DragValue::new(&mut hold)
            .range(0..=MAX_HOLD)
            .speed(0.05)
            .custom_formatter(|value, _| if value < 1.0 { plain.into() } else { format!("停 {value} 拍") })
            .custom_parser(|text| text.trim_matches(|letter: char| !letter.is_ascii_digit()).parse().ok());
        let field = ui.add_enabled(shot.seconds.is_none(), field).labelled_by(title);
        if field.on_hover_text(hint).on_disabled_hover_text("正在使用自訂秒數").changed() {
            self.pin_lengths(plan);
            self.edit_selected(|item| item.shot.hold = hold);
        }
        let mut own = shot.seconds.is_some();
        let hint = "直接指定秒數，換片段的時刻不對齊拍點；下一段會再回到拍點上";
        if ui.checkbox(&mut own, "自訂秒數").on_hover_text(hint).changed() {
            // 從各自現在的長度開始改，勾選的當下畫面才不會動。
            let lengths: HashMap<u64, f64> = plan
                .places()
                .filter_map(|(index, span, _)| Some((self.document.items.get(index)?.id, span.end - span.start)))
                .collect();
            if own {
                self.pin_lengths(plan);
            }
            self.edit_selected(|item| {
                let now = lengths.get(&item.id).copied().unwrap_or(1.0);
                item.shot.seconds = own.then(|| limit(&item.shot, (now * 100.0).round() / 100.0));
            });
        }
        if let Some(mut seconds) = shot.seconds {
            let longest = limit(shot, 3600.0);
            let field = egui::DragValue::new(&mut seconds).range(SHORTEST..=longest).speed(0.01).suffix(" 秒");
            let field = ui.add(field);
            let field = if video { field.on_hover_text(format!("影片從起點算起剩下 {longest:.2} 秒")) } else { field };
            if field.changed() {
                self.edit_selected(|item| item.shot.seconds = Some(limit(&item.shot, seconds)));
            }
        }
    }

    fn subject_section(&mut self, ui: &mut Ui, index: usize) {
        let shot = &self.document.items[index].shot;
        if shot.whole {
            return;
        }
        let found = shot.found;
        section(ui, "主體定位", |ui| {
            ui.weak("在原圖上：圈內拖曳移動，圓周拖曳或滾輪縮放。");
            if let Some(found) = found {
                let Circle { x, y, radius } = found.circle;
                ui.monospace(format!("圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px"));
            }
            ui.horizontal_wrapped(|ui| {
                let count = self.selected.len();
                let text = if count > 1 { format!("重新偵測選取的 {count} 個片段") } else { "重新偵測這個片段".into() };
                if ui.button(text).clicked() {
                    self.detect_again(&self.selected.clone());
                }
                let pick = ui.toggle_value(&mut self.viewer.picking, "點選主體位置");
                if pick.on_hover_text("按下後在原圖上點一下主體中心，會自動吸附到圓形邊緣").clicked() {
                    self.settings.source_open = true;
                    self.current = index; // 原圖要換成面板上的這一張。
                }
            });
        });
    }

    /// 疊在主畫面上的子畫面。
    fn cover_section(&mut self, ui: &mut Ui, id: u64) {
        let Some(cover) = self.document.cover(id).cloned() else {
            return;
        };
        let mut layer = cover.layer.clone();
        let canvas = self.document.setup.canvas;
        section(ui, &format!("子畫面　{}", cover.media.name), |ui| {
            ui.weak("直接在成品上拖曳就能移動，拖四個角或滾輪可以縮放。");
            ui.horizontal_wrapped(|ui| {
                share(ui, "X", &mut layer.x, -1.0..=2.0, "中心的水平位置，50% 是正中央");
                share(ui, "Y", &mut layer.y, -1.0..=2.0, "中心的垂直位置，50% 是正中央");
                share(ui, "寬度", &mut layer.width, 0.02..=4.0, "佔畫面寬度的比例，高度會跟著等比縮放");
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("置中 X").on_hover_text("左右置中，上下位置不變").clicked() {
                    layer.x = 0.5;
                }
                if ui.button("置中 Y").on_hover_text("上下置中，左右位置不變").clicked() {
                    layer.y = 0.5;
                }
                if ui.button("填滿寬度").clicked() {
                    (layer.x, layer.width) = (0.5, 1.0);
                }
                let native = f64::from(cover.media.size.width) / f64::from(canvas.width);
                if ui.button("原始大小").on_hover_text("以原始像素呈現，不重新取樣").clicked() {
                    layer.width = native.clamp(0.02, 4.0);
                }
            });
            if let Some(footage) = &mut layer.footage {
                if start_row(ui, footage) {
                    layer.length = layer.length.min(footage.rest()).max(SHORTEST);
                }
            }
            let longest = layer.footage.map_or(3600.0, |footage| footage.rest()).max(SHORTEST);
            ui.horizontal_wrapped(|ui| {
                number(ui, "開始", &mut layer.at, 0.0..=86_400.0, 0.02, " 秒").on_hover_text("從成品的第幾秒開始顯示");
                number(ui, "長度", &mut layer.length, SHORTEST..=longest, 0.02, " 秒");
            });
            let audible = cover.media.video.as_ref().is_some_and(|video| video.sound);
            if let Some(footage) = layer.footage.as_mut().filter(|_| audible) {
                own_sound(ui, footage);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("移到主畫面").on_hover_text("接在播放位置那一段的後面").clicked() {
                    self.cover_to_main(id, None);
                }
                if ui.button("移除").clicked() {
                    self.remove_picked();
                }
            });
        });
        if (layer.at, layer.length) != (cover.layer.at, cover.layer.length) {
            // 從這次編輯之前的軌道找起：拖過別的片段上方時讓開，離開後就回到原本那一條。
            let wanted = self.history.settled().cover(id).map_or(layer.track, |cover| cover.layer.track);
            layer.track = self.document.free_cover_track(wanted, (layer.at, layer.at + layer.length), Some(id));
        }
        if let Some(current) = self.document.cover_mut(id).filter(|current| current.layer != layer) {
            current.layer = layer;
        }
    }

    // ------------------------------------------------------------ 音樂

    fn music_page(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("音樂檔…").on_hover_text("選一個音樂或影片檔，影片只取聲音").clicked() {
                self.pick_music(frame);
            }
            if ui.button("從 YouTube…").on_hover_text("貼上影片連結，下載聲音後可以框選要用的段落").clicked() {
                self.ask_youtube();
            }
            if ui.button("音樂素材庫…").on_hover_text("從音樂素材庫挑選用過的音樂或片段（Ctrl+M），也可以直接拖到音樂軌上").clicked() {
                self.show_library(true);
            }
        });
        ui.add_space(4.0);
        let id = match self.pick {
            Some(Pick::Sound(id)) => Some(id),
            _ => self.document.main_song().map(|song| song.id),
        };
        if self.document.songs.len() > 1 {
            section(ui, "音樂軌上的音樂", |ui| {
                let songs: Vec<_> = self.document.songs.iter().map(|song| (song.id, song.sound.clone())).collect();
                for (song, sound) in songs {
                    let text = format!("音樂 {}　{}　{}", sound.track + 1, clock(sound.at), sound.title);
                    if ui.selectable_label(Some(song) == id, text).clicked() {
                        self.pick = Some(Pick::Sound(song));
                    }
                }
            });
        }
        match id {
            Some(id) => self.song_section(ui, id),
            None => {
                ui.weak("還沒有音樂。把音樂檔拖進視窗，或從音樂素材庫拖到下面的音樂軌；沒有音樂也可以輸出。");
                ui.add_space(4.0);
            }
        }
        self.rhythm_section(ui);
        section(ui, "整支影片的音樂", |ui| {
            ui.horizontal_wrapped(|ui| {
                let setup = &mut self.document.setup;
                ui.checkbox(&mut setup.fade_on, "音樂淡入淡出").on_hover_text(
                    "在影片的開頭與結尾淡化音樂軌，影片原本的聲音不受影響。\n和單段音樂的淡化重疊時，取比較小聲的那個",
                );
                ui.add_enabled_ui(setup.fade_on, |ui| {
                    number(ui, "淡入", &mut setup.fade.0, 0.0..=20.0, 0.02, " 秒");
                    number(ui, "淡出", &mut setup.fade.1, 0.0..=20.0, 0.02, " 秒");
                });
            });
        });
    }

    fn song_section(&mut self, ui: &mut Ui, id: u64) {
        let Some(song) = self.document.song(id).cloned() else {
            return;
        };
        let mut sound = song.sound.clone();
        let analysing = self.studio.is_analysing(&sound.path);
        let mut hint = self.wanted_tempo(&song);
        section(ui, &song.sound.title, |ui| {
            let (start, end) = sound.range;
            ui.label(format!("[{} → {}]　{:.2} 秒", clock(start), clock(end), end - start));
            ui.horizontal_wrapped(|ui| {
                if ui.button("重新選取片段…").on_hover_text("用同一個音源重新框選要用的段落").clicked() {
                    self.trim_again(id);
                }
                if ui.button("移除").clicked() {
                    self.pick = Some(Pick::Sound(id));
                    self.remove_picked();
                }
            });
            ui.horizontal_wrapped(|ui| {
                number(ui, "開始", &mut sound.at, 0.0..=86_400.0, 0.02, " 秒").on_hover_text("從影片的第幾秒開始放");
                share(ui, "音量", &mut sound.volume, 0.0..=MAX_VOLUME, "100% 是原本的音量");
                ui.checkbox(&mut sound.mute, "靜音");
            });
            ui.horizontal_wrapped(|ui| {
                let longest = sound.seconds().min(60.0);
                if ui.checkbox(&mut sound.fade_on, "這一段淡入淡出").changed() && sound.fade == (0.0, 0.0) {
                    // 還沒設定過秒數，打開之後要聽得出來。
                    let (fade_in, fade_out) = Setup::default().fade;
                    sound.fade = (fade_in.min(longest / 2.0), fade_out.min(longest / 2.0));
                }
                ui.add_enabled_ui(sound.fade_on, |ui| {
                    number(ui, "這一段淡入", &mut sound.fade.0, 0.0..=longest, 0.02, " 秒");
                    number(ui, "這一段淡出", &mut sound.fade.1, 0.0..=longest, 0.02, " 秒");
                });
            });
            ui.checkbox(&mut sound.leads, "畫面跟著這首的節拍")
                .on_hover_text("音效或旁白不用勾；好幾首重疊時聽先開始的那一首");
            if !sound.leads {
                return;
            }
            let source = self.document.setup.beat_track.filter(|&track| track != sound.track);
            if let Some(track) = source {
                ui.weak(format!("現在只用「音樂 {}」的節拍，這一首暫時不影響畫面。", track + 1));
            }
            let bpm = sound.pulse.as_ref().map(|pulse| pulse.bpm);
            ui.horizontal_wrapped(|ui| {
                match (&sound.pulse, bpm) {
                    _ if analysing => ui.weak("分析拍點中…"),
                    (Some(pulse), Some(bpm)) => {
                        ui.label(RichText::new(format!("{bpm:.1} BPM")).strong());
                        // 拍點是整首的，這裡只算用到的這一段。
                        let used = pulse.beats.iter().filter(|beat| (start..=end).contains(beat)).count();
                        ui.weak(format!("這一段有 {used} 個拍點"))
                    }
                    _ => ui.weak("還沒有拍點"),
                };
            });
            ui.horizontal_wrapped(|ui| {
                let title = title(ui, "指定 BPM", 64.0);
                let field = egui::DragValue::new(&mut hint)
                    .range(0.0..=400.0)
                    .speed(0.2)
                    .max_decimals(1)
                    .update_while_editing(false)
                    .custom_formatter(|value, _| if value < 1.0 { "自動".into() } else { format!("{value:.1}") });
                let field = ui.add(field).labelled_by(title).on_hover_text("拍子抓成一半或兩倍時輸入大概的 BPM，放開或按 Enter 就會重新分析；\n歌曲中途變速時仍然會跟著變。0 是自動");
                if field.changed() {
                    self.tempo = Some((id, hint)); // 拖曳中先記著，放開才重新分析。
                }
                let round = |bpm: f64| (bpm * 10.0).round() / 10.0;
                // 指定 BPM 之後會自動分析，只有還沒有拍點時（例如剛裝好 FFmpeg）才需要自己按。
                if sound.pulse.is_none() && !analysing && ui.button("分析拍點").clicked() {
                    self.set_tempo(id, hint);
                }
                for (text, scale) in [("BPM ×2", 2.0), ("BPM ÷2", 0.5)] {
                    if ui.add_enabled(bpm.is_some(), egui::Button::new(text)).clicked() {
                        self.set_tempo(id, round(bpm.unwrap_or_default() * scale).clamp(1.0, 400.0));
                    }
                }
            });
        });
        if sound.at != song.sound.at {
            // 拖曳數字的途中一直從原本的那一軌算起，拖回來才會回到原位，節拍來源也一樣。
            let before = self.history.settled();
            let (from, source) = match before.song(id) {
                Some(song) => (song.sound.track, before.setup.beat_track),
                None => (sound.track, self.document.setup.beat_track),
            };
            sound.track = self.document.free_music_track(from, (sound.at, sound.end()), Some(id));
            self.document.place_song(id, sound, from, source);
        } else if let Some(current) = self.document.song_mut(id).filter(|current| current.sound != sound) {
            current.sound = sound;
        }
    }

    /// 照片跟著音樂換的方式。
    fn rhythm_section(&mut self, ui: &mut Ui) {
        let plan = self.plan();
        // 還在分析的先當作有拍點，選項才不會閃一下。
        let pending = |song: &Song| self.document.guides(song) && self.studio.is_analysing(&song.sound.path);
        let follows = plan.score.follows || self.document.songs.iter().any(pending);
        section(ui, "節奏", |ui| {
            self.beat_source_row(ui);
            let setup = &mut self.document.setup;
            let mut fixed = false;
            ui.horizontal_wrapped(|ui| {
                let align = |ui: &mut Ui| ui.selectable_value(&mut setup.uniform, false, "拍點對齊");
                let hint = "要有音樂，而且打開了「畫面跟著這首的節拍」";
                ui.add_enabled_ui(follows, align).inner.on_disabled_hover_text(hint);
                let button = ui.selectable_value(&mut setup.uniform, true, "固定節奏（每張等長）");
                fixed = button.on_hover_text("照片和影片都放一樣久，已經調整過的長度會取消。\n歌曲速度變化大時，建議用「拍點對齊」").changed();
            });
            if fixed {
                self.document.even_out();
            }
            if self.document.setup.uniform {
                self.uneven_rows(ui);
            } else if !follows {
                ui.weak("沒有可以跟的拍點，先照「每張」的秒數一個接一個放。");
            }
            if !self.document.setup.uniform && follows {
                self.beat_rows(ui);
            } else {
                self.step_rows(ui);
            }
            let fill = egui::Checkbox::new(&mut self.document.setup.fill_audio, "最後一張撐到結尾");
            ui.add_enabled(follows, fill)
                .on_hover_text("音樂比較長時，最後一張照片會一直停到音樂結束")
                .on_disabled_hover_text("要有音樂，而且打開了「畫面跟著這首的節拍」");
            let last = plan.score.spans.len().checked_sub(1).and_then(|place| plan.item(place));
            let last = last.and_then(|index| self.document.items.get(index)).map(|item| &item.shot);
            if let Some(shot) = last.filter(|_| follows && self.document.setup.fill_audio) {
                if shot.footage.is_some() {
                    ui.weak("最後一段是影片，播完就沒有畫面，不會撐到結尾。");
                } else if shot.seconds.is_some() {
                    ui.weak("最後一段用了自訂秒數，不會撐到結尾。");
                }
            }
            if self.document.active().next().is_none() {
                return;
            }
            match (&plan.error, &plan.score.notice) {
                (Some(error), _) => {
                    ui.colored_label(theme::WARN, error);
                }
                (None, Some(notice)) => {
                    ui.colored_label(theme::WARN, format!("⚠ {notice}。{}。", plan.score.advice));
                }
                (None, None) => {
                    ui.weak(format!("✓ {} 段，影片長 {}", plan.score.spans.len(), clock(plan.total())));
                }
            }
        });
    }

    /// 照片跟著哪一條音樂軌。只有一條時沒有得選，就不佔位置。
    fn beat_source_row(&mut self, ui: &mut Ui) {
        const ALL: &str = "全部音樂（依時間先後）";
        let (tracks, current) = (self.document.music_tracks(), self.document.setup.beat_track);
        if tracks < 2 && current.is_none() {
            return;
        }
        let name = |track: u32| {
            let songs = self.document.songs.iter().filter(|song| song.sound.track == track);
            let first = songs.min_by(|first, second| first.sound.at.total_cmp(&second.sound.at));
            format!("音樂 {}　{}", track + 1, first.map_or("", |song| &song.sound.title))
        };
        let names: Vec<String> = (0..tracks).map(name).collect();
        let mut chosen = current;
        ui.horizontal_wrapped(|ui| {
            let title = title(ui, "節拍來源", 190.0);
            let text = current.and_then(|track| names.get(track as usize)).map_or(ALL, String::as_str);
            let menu = egui::ComboBox::from_id_salt("beat-source").selected_text(text).width(190.0).truncate();
            let menu = menu.show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen, None, ALL);
                for (track, name) in (0..).zip(&names) {
                    ui.selectable_value(&mut chosen, Some(track), name);
                }
            });
            menu.response.labelled_by(title).on_hover_text(
                "照片跟著哪一條音樂軌的拍點換，聽到的聲音不變。\n「全部音樂」是每一段用當時那首的拍點，重疊時聽先開始的那一首",
            );
        });
        if chosen != current {
            self.document.set_beat_track(chosen);
        }
    }

    /// 「拍點對齊」的參數。
    fn beat_rows(&mut self, ui: &mut Ui) {
        // 鋪滿時總長固定，每張幾拍只用來和指定了拍數的照片比例分配。
        let photos = self.document.active().map(|item| &item.shot);
        let photos = photos.filter(|shot| shot.footage.is_none() && shot.seconds.is_none());
        let own: BTreeSet<bool> = photos.map(|shot| shot.hold > 0).collect();
        let mixed = own.len() > 1;
        let mut resync = false;
        let setup = &mut self.document.setup;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!setup.fit || mixed, |ui| {
                let field = number(ui, "每張幾拍", &mut setup.beats_per_photo, 1..=32, 0.05, "");
                resync = field.changed();
                let hint = if setup.fit { "「鋪滿整首」時，用來和指定了拍數的照片比例分配" } else { "沒有另外指定長度的照片停幾拍" };
                field.on_hover_text(hint).on_disabled_hover_text("「鋪滿整首」會自動分配，取消勾選才能自己決定");
            });
            number(ui, "略過前幾拍", &mut setup.offset, 0..=512, 0.1, "");
            ui.checkbox(&mut setup.fit, "鋪滿整首").on_hover_text("自動分配每張幾拍，剛好把音樂用完");
        });
        if resync {
            self.document.sync_step();
        }
    }

    /// 不對拍時的參數：每張幾秒，或是由 BPM 算出來。
    fn step_rows(&mut self, ui: &mut Ui) {
        let known = self.document.bpm().is_some();
        let mut resync = false;
        let setup = &mut self.document.setup;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(known, |ui| {
                let field = number(ui, "每張幾拍", &mut setup.beats_per_photo, 1..=32, 0.05, "");
                resync = field.changed();
                field.on_disabled_hover_text("還不知道音樂的速度，請直接調整「每張」的秒數");
            });
            number(ui, "每張", &mut setup.step, 0.05..=10.0, 0.005, " 秒");
        });
        if resync {
            self.document.sync_step();
        }
        // 自己輸入的秒數不會被蓋掉；想照音樂的速度時再按。
        if let Some(step) = self.document.beat_step().filter(|step| (step - self.document.setup.step).abs() > 0.0005) {
            if ui.button(format!("照 BPM 改成 {step:.3} 秒")).on_hover_text("60 ÷ BPM × 每張幾拍").clicked() {
                self.document.setup.step = step;
            }
        }
    }

    /// 固定節奏時，說明還有哪些片段的長度不一樣。
    fn uneven_rows(&mut self, ui: &mut Ui) {
        let step = self.document.setup.step;
        let own = |item: &&Item| item.shot.hold > 0 || item.shot.seconds.is_some();
        let changed = self.document.active().filter(own).count();
        let short = |item: &&Item| !own(item) && item.shot.footage.is_some_and(|footage| footage.rest() < step - 0.001);
        let short = self.document.active().filter(short).count();
        if changed > 0 {
            ui.horizontal_wrapped(|ui| {
                ui.weak(format!("{changed} 段有自己的長度"));
                if ui.button("全部改成等長").clicked() {
                    self.document.even_out();
                }
            });
        }
        if short > 0 {
            ui.weak(format!("{short} 段影片不到 {step:.2} 秒，只能放到播完。"));
        }
    }

    // ------------------------------------------------------------ 文字

    fn text_page(&mut self, ui: &mut Ui) {
        if ui.button("＋ 加入標題").on_hover_text("從播放位置開始顯示（T）").clicked() {
            self.add_title();
        }
        ui.add_space(4.0);
        let mut removed = None;
        let picked = self.pick;
        let fonts = &mut self.fonts;
        for (index, title_clip) in self.document.setup.texts.titles.iter_mut().enumerate() {
            let chosen = picked == Some(Pick::Title(index));
            let name = title_clip.text.lines().next().unwrap_or_default().trim();
            let head = format!("標題 {}　{}　{}", index + 1, clock(title_clip.at), if name.is_empty() { "（空白）" } else { name });
            if ui.selectable_label(chosen, head).clicked() {
                self.pick = Some(Pick::Title(index));
            }
            if !chosen {
                continue;
            }
            section(ui, "選取的標題", |ui| {
                let field = egui::TextEdit::singleline(&mut title_clip.text).hint_text("要顯示的標題文字");
                let field = ui.add(field.desired_width(f32::INFINITY));
                field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "標題文字"));
                if std::mem::take(&mut self.focus_title) {
                    field.request_focus();
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field.id) {
                        let all = egui::text::CCursorRange::select_all_str(&title_clip.text);
                        state.cursor.set_char_range(Some(all));
                        state.store(ui.ctx(), field.id);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    number(ui, "開始", &mut title_clip.at, 0.0..=86_400.0, 0.02, " 秒");
                    let title = title(ui, "顯示時間", 64.0);
                    let field = seconds_field(&mut title_clip.seconds, "到結尾").range(0.0..=86_400.0);
                    let field = ui.add(field).labelled_by(title).on_hover_text("顯示幾秒；調到 0 就是一直到影片結束");
                    if field.changed() && title_clip.seconds > 0.0 {
                        title_clip.seconds = title_clip.seconds.max(SHORTEST);
                    }
                });
                style_rows(ui, "title", &mut title_clip.style, fonts);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut title_clip.style.on, "顯示這個標題");
                    if ui.button("移除標題").clicked() {
                        removed = Some(index);
                    }
                });
            });
        }
        if let Some(index) = removed {
            self.pick = Some(Pick::Title(index));
            self.remove_picked();
        }
        section(ui, "拍攝日期", |ui| {
            let texts = &mut self.document.setup.texts;
            ui.checkbox(&mut texts.date.on, "顯示拍攝日期");
            if !texts.date.on {
                return;
            }
            ui.horizontal(|ui| {
                let title = ui.label("格式").id;
                ui.add(egui::TextEdit::singleline(&mut texts.date_format).desired_width(150.0))
                    .labelled_by(title)
                    .on_hover_text("yyyy 年　MM 月　dd 日　HH 時　mm 分　ss 秒，其他文字原樣保留");
            });
            style_rows(ui, "date", &mut texts.date, &mut self.fonts);
            let recorded = |item: &&Item| matches!(item.media.taken, Some((_, TimeSource::Taken)));
            let unknown = self.document.active().filter(|item| !recorded(item)).count();
            if unknown > 0 {
                ui.weak(format!("有 {unknown} 段沒有相機寫入的拍攝時間，不會顯示日期。"));
            }
        });
        ui.weak("直接在成品預覽上拖曳文字就能調整位置。");
    }

    // ------------------------------------------------------------ 效果

    fn effects_page(&mut self, ui: &mut Ui) {
        let effects = &mut self.document.setup.effects;
        section(ui, "節拍效果", |ui| {
            ui.checkbox(&mut effects.on, "節拍動態效果");
            ui.add_enabled_ui(effects.on, |ui| {
                ui.horizontal_wrapped(|ui| {
                    number(ui, "拍點放大", &mut effects.zoom, 0.0..=30.0, 0.1, " %")
                        .on_hover_text("踩到拍點時放大多少再縮回，以主體為中心；0 是不縮放");
                    number(ui, "閃光", &mut effects.flash, 0.0..=80.0, 0.3, " %").on_hover_text(
                        "踩到拍點時的閃光強度；0 是不閃。\n為了避免造成光敏感觀眾不適，每秒最多閃不到 3 次",
                    );
                });
                // 放大與閃光都是 0 就沒有東西會跟著「時機」動。
                let row = ui.add_enabled_ui(effects.zoom > 0.0 || effects.flash > 0.0, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("時機");
                        ui.selectable_value(&mut effects.trigger, Trigger::Beat, "每一拍");
                        ui.selectable_value(&mut effects.trigger, Trigger::Cut, "換片段時");
                    });
                });
                row.response.on_disabled_hover_text("「拍點放大」與「閃光」都是 0，沒有效果可以觸發");
            });
        });
        section(ui, "轉場", |ui| {
            let hint = "換片段時不直接切，用轉場接起來；和「節拍動態效果」各自開關";
            let switch = ui.checkbox(&mut effects.transition_on, "使用轉場").on_hover_text(hint);
            if switch.changed() && effects.transition_on && effects.transition == Transition::None {
                effects.transition = Transition::Fade; // 還沒選過種類，打開就要看得到。
            }
            ui.add_enabled_ui(effects.transition_on, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (transition, name) in [(Transition::Fade, "淡化"), (Transition::Slide, "滑動")] {
                        ui.selectable_value(&mut effects.transition, transition, name);
                    }
                    number(ui, "轉場長度", &mut effects.transition_seconds, 0.03..=2.0, 0.01, " 秒")
                        .on_hover_text("最長不超過該片段時間的一半");
                });
            });
        });
        ui.weak("按播放或拉動播放頭就能看到效果。");
    }

    // ------------------------------------------------------------ 畫面

    fn picture_page(&mut self, ui: &mut Ui) {
        self.target_section(ui);
        self.canvas_section(ui);
        self.encode_section(ui);
    }

    fn target_section(&mut self, ui: &mut Ui) {
        section(ui, "成品中的主體位置與大小", |ui| {
            ui.weak("在成品上：圈內拖曳移動，圓周拖曳或滾輪縮放。靠近中線會吸住，按住 Alt 暫時不吸。");
            let Circle { x, y, radius } = self.document.target_pixels();
            ui.monospace(format!("圓心 ({x:.0}, {y:.0})　半徑 {radius:.0}px"));
            let item = self.document.items.get(self.current);
            let subject = item.and_then(Item::subject);
            let missing = match item {
                None => "還沒有照片或影片",
                Some(item) if item.shot.whole => "這張是「整張放進畫面」，不對齊主體",
                Some(_) => "這張還沒有主體的圓，請先在原圖上標出主體",
            };
            ui.horizontal_wrapped(|ui| {
                if ui.button("置中 X").on_hover_text("左右置中，上下位置不變").clicked() {
                    self.document.setup.target.x = 0.5;
                }
                if ui.button("置中 Y").on_hover_text("上下置中，左右位置不變").clicked() {
                    self.document.setup.target.y = 0.5;
                }
                if ui.button("填滿 80%").clicked() {
                    self.document.setup.target = Document::default().setup.target;
                }
                let native = ui.add_enabled(subject.is_some(), egui::Button::new("原始大小 100%"));
                // 提示要在停用時也掛上去，不能等有圓才處理這個按鈕。
                let native = native.on_hover_text("讓這張以原始像素呈現，不重新取樣").on_disabled_hover_text(missing);
                if let Some(subject) = subject.filter(|_| native.clicked()) {
                    let target = self.document.target_pixels();
                    self.document.set_target_pixels(Circle { radius: subject.radius, ..target });
                }
            });
            let scales: Vec<f64> = self.document.scales().collect();
            if scales.is_empty() {
                return;
            }
            let lowest = scales.iter().copied().fold(f64::MAX, f64::min) * 100.0;
            let highest = scales.iter().copied().fold(0.0, f64::max) * 100.0;
            let reduced = scales.iter().filter(|&&scale| is_reduced(scale)).count();
            let here = subject.map_or("此張 —".into(), |subject| percent(radius / subject.radius));
            ui.label(format!("縮放（原圖 = 100%）：{here}　｜　全部 {lowest:.0}%～{highest:.0}%"));
            if reduced > 0 {
                let text = format!("⚠ {reduced} 個片段被縮小，按「依原圖解析度」調整畫布即可保留細節");
                ui.colored_label(theme::WARN, text);
            } else {
                ui.weak("✓ 每個片段的主體像素都不少於原圖");
            }
        });
    }

    /// 解析度選單，上方工具列與「畫面」分頁共用。
    pub(super) fn canvas_menu(&mut self, ui: &mut Ui, id: &str) -> Response {
        let canvas = &mut self.document.setup.canvas;
        let Size { width, height } = *canvas;
        let known = PRESETS.iter().find(|preset| (preset.0, preset.1) == (width, height));
        let name = known.map_or("自訂", |preset| preset.2);
        let menu = egui::ComboBox::from_id_salt(id).selected_text(format!("{width}×{height} {name}")).width(150.0);
        let menu = menu.show_ui(ui, |ui| {
            for (width, height, name) in PRESETS {
                ui.selectable_value(canvas, Size { width, height }, format!("{width}×{height} {name}"));
            }
        });
        menu.response
    }

    fn canvas_section(&mut self, ui: &mut Ui) {
        section(ui, "解析度與補邊", |ui| {
            ui.horizontal_wrapped(|ui| {
                let title = title(ui, "解析度", 160.0);
                self.canvas_menu(ui, "preset").labelled_by(title);
            });
            let document = &mut self.document;
            ui.horizontal_wrapped(|ui| {
                let Size { width, height } = &mut document.setup.canvas;
                for (label, side) in [("寬", width), ("高", height)] {
                    // 編碼器只接受偶數的寬高。
                    if number(ui, label, side, MIN_SIDE..=7680, 2.0, "").changed() {
                        *side &= !1;
                    }
                }
                let button = ui.button("依原圖解析度");
                let hover = "維持目前構圖，把畫布換成剛好每個片段都不必縮小的大小，可能比現在大，也可能比較小";
                if !button.on_hover_text(hover).clicked() {
                    return;
                }
                match document.native_canvas() {
                    Some(size) if size.width.max(size.height) <= 7680 => {
                        document.setup.canvas = size;
                        self.status = format!("解析度設為 {}×{}，沒有任何片段被縮小", size.width, size.height);
                    }
                    Some(size) => {
                        let text = format!(
                            "需要 {}×{}，超過上限 7680。\n把成品中的主體調大一點，需要的畫布就會變小。",
                            size.width, size.height
                        );
                        self.notice = Some(("畫布太大".into(), text));
                    }
                    None => self.notice = Some(("還不能計算".into(), "請先加入照片或影片並完成偵測".into())),
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("補邊");
                for (fill, name) in [(Fill::Blur, "模糊底圖"), (Fill::Black, "黑邊"), (Fill::Edge, "邊緣延伸")] {
                    ui.selectable_value(&mut document.setup.fill, fill, name);
                }
            });
        });
    }

    fn encode_section(&mut self, ui: &mut Ui) {
        section(ui, "輸出品質", |ui| {
            let setup = &mut self.document.setup;
            ui.horizontal_wrapped(|ui| {
                number(ui, "FPS", &mut setup.fps, 10..=60, 0.1, "");
                number(ui, "畫質 CRF", &mut setup.crf, 0..=51, 0.1, "")
                    .on_hover_text("越小畫質越好、檔案越大；18 幾乎看不出差別");
            });
            ui.weak("快速輸出與顯示卡編碼是這台電腦的偏好，每個專案共用。");
            let on = |on| if on { "開" } else { "關" };
            let Settings { fast, gpu, .. } = self.settings;
            ui.label(format!("快速輸出：{}　顯示卡編碼：{}", on(fast), on(gpu)));
            if gpu {
                ui.weak(self.encoder_status());
            }
            // 驅動太舊時，說明與下載頁的連結也在那裡。
            if ui.link("到「設定」調整…").clicked() {
                self.open_settings();
            }
        });
    }
}
