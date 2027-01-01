//! 左側的素材清單，也就是主畫面片段的順序：四種檢視方式、選取、拖曳排序與檢查偵測結果。

use super::{open_with_system, timeline::Dragged, viewer::fit, App};
use crate::{
    model::{Item, Media},
    tasks::{self, Search},
    theme::{WARN, YELLOW},
    trim::clock,
};
use eframe::egui::{
    self, pos2, style::ScrollAnimation, vec2, Align2, Color32, DragAndDrop, FontId, Galley, Id, Key, LayerId,
    Modifiers, Order, PointerButton, Pos2, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use mirrorbeat::{detect::Found, photo};
use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
    path::PathBuf,
    sync::Arc,
};

const REVIEWED: &str = "需檢查的片段都看完了";

/// 照片清單的一種檢視方式。
pub(super) struct View {
    /// 存進設定的代號。
    code: &'static str,
    pub name: &'static str,
    /// 縮圖的邊長。
    side: f32,
    /// 由左到右排成格子，文字放在縮圖下面。
    grid: bool,
}

/// 依序對應 Ctrl+1 到 Ctrl+4。
pub(super) static VIEWS: [View; 4] = [
    View { code: "list", name: "詳細清單", side: 84.0, grid: false },
    View { code: "compact", name: "精簡清單", side: 34.0, grid: false },
    View { code: "grid_s", name: "小縮圖", side: 76.0, grid: true },
    View { code: "grid_l", name: "大縮圖", side: 150.0, grid: true },
];

/// 照片清單在畫面上的狀態。
#[derive(Default)]
pub(super) struct List {
    /// 按住 Shift 選一整段時的起點。
    anchor: usize,
    /// 目前這張換了，要捲到看得見。
    reveal: bool,
    /// 上次畫出來時一列幾張、一頁幾列，方向鍵用。
    columns: usize,
    rows: usize,
}

/// 拖曳中的是主畫面選取的片段，從清單或時間軸拖起來都一樣。
pub(super) struct Moving;

/// 各張照片排在哪裡。座標從內容的左上角算起。
struct Grid {
    count: usize,
    columns: usize,
    cell: Vec2,
    /// 排成格子時插入線是直的。
    upright: bool,
}

impl Grid {
    fn new(view: &View, width: f32, count: usize) -> Self {
        let (columns, height) = if view.grid {
            ((width / (view.side + 12.0)) as usize, view.side + 30.0)
        } else {
            (1, view.side + 8.0)
        };
        let columns = columns.max(1);
        Self {
            count,
            columns,
            cell: vec2(width / columns as f32, height),
            upright: view.grid,
        }
    }

    fn height(&self) -> f32 {
        self.count.div_ceil(self.columns) as f32 * self.cell.y
    }

    fn cell(&self, place: usize) -> Rect {
        let corner = vec2((place % self.columns) as f32, (place / self.columns) as f32) * self.cell;
        Rect::from_min_size(corner.to_pos2(), self.cell)
    }

    /// 這段高度裡看得到的照片。
    fn visible(&self, top: f32, bottom: f32) -> Range<usize> {
        let row = |y: f32| (y.max(0.0) / self.cell.y) as usize;
        let end = ((row(bottom) + 1) * self.columns).min(self.count);
        (row(top) * self.columns).min(end)..end
    }

    /// 在這裡放開時會插到第幾張之前，以及指示線的兩端。
    fn slot(&self, point: Pos2) -> (usize, [Pos2; 2]) {
        let Vec2 { x: width, y: height } = self.cell;
        if !self.upright {
            let slot = ((point.y / height).round().max(0.0) as usize).min(self.count);
            let y = slot as f32 * height;
            return (slot, [pos2(0.0, y), pos2(width, y)]);
        }
        let last = self.count.saturating_sub(1) / self.columns;
        let row = (point.y.max(0.0) / height) as usize;
        let column = if row > last { self.columns } else { (point.x / width).round().max(0.0) as usize };
        let row = row.min(last);
        let slot = (row * self.columns + column.min(self.columns)).min(self.count);
        // 同一個位置在上一列的尾端與下一列的開頭都放得到，線畫在滑鼠這一列。
        let x = (slot - row * self.columns) as f32 * width;
        let top = row as f32 * height;
        (slot, [pos2(x, top + 2.0), pos2(x, top + height - 2.0)])
    }
}

fn taken(media: &Media) -> String {
    let Some((time, source)) = media.taken else {
        return "時間未知".into();
    };
    let time = time.format("%Y-%m-%d %H:%M:%S");
    match source {
        photo::TimeSource::Taken => time.to_string(),
        other => format!("{time}（{}）", other.label()),
    }
}

/// 影片長度、停多久與不輸出；都沒有就是空的。
fn extra(item: &Item) -> String {
    let mut text = String::new();
    if let Some(video) = &item.media.video {
        text += &format!("　影片 {}", clock(video.seconds));
    }
    if let Some(seconds) = item.shot.seconds {
        text += &format!("　停 {seconds:.2} 秒");
    } else if item.shot.hold > 0 {
        text += &format!("　停 {} 拍", item.shot.hold);
    }
    if item.shot.skip {
        text += "　不輸出";
    }
    text
}

/// 偵測結果：短記號與完整的說明。
fn state(item: &Item) -> (&'static str, String) {
    match item.shot.found {
        _ if item.shot.whole => ("✓", "✓ 原圖／未對齊".into()),
        None => ("⚠", "⚠ 找不到主體，請手動指定".into()),
        Some(_) if !item.is_sure() => ("⚠", "⚠ 請檢查".into()),
        Some(found) => ("✓", format!("✓ 半徑 {:.0}px", found.circle.radius)),
    }
}

/// 排好的一行字；放不下就截斷並加上「…」。
fn line(ui: &Ui, text: String, size: f32, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

fn paint_picture(painter: &egui::Painter, area: Rect, item: &Item, tint: Color32) {
    let (shown, _) = fit(area, item.media.size);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(item.media.thumbnail.id(), shown, whole, tint);
}

fn paint_item(ui: &Ui, area: Rect, number: usize, item: &Item, view: &View) {
    let visuals = ui.visuals();
    let faint = visuals.weak_text_color();
    let skip = item.shot.skip;
    let color = if skip { faint } else { visuals.text_color() };
    let (sign, status) = state(item);
    let hue = match item.shot.found {
        _ if skip || item.is_sure() => faint,
        None => visuals.error_fg_color,
        Some(_) => WARN,
    };
    let picture = if view.grid {
        Rect::from_center_size(pos2(area.center().x, area.top() + 4.0 + view.side / 2.0), Vec2::splat(view.side))
    } else {
        Rect::from_center_size(pos2(area.left() + 4.0 + view.side / 2.0, area.center().y), Vec2::splat(view.side))
    };
    paint_picture(ui.painter(), picture, item, if skip { Color32::from_gray(90) } else { Color32::WHITE });

    let put = |text: &Arc<Galley>, x: f32, y: f32| {
        ui.painter().galley(pos2(x, y - text.size().y / 2.0), text.clone(), color);
    };
    let name = format!("{number}. {}", item.media.name);
    let gap = 6.0;
    if view.grid {
        // 名稱太長時先截斷名稱，記號一定看得到。
        let mark = line(ui, format!("{sign}{}", extra(item)), 12.0, hue, area.width() - 8.0);
        let name = if view.side < 100.0 { format!("{number}.") } else { name };
        let name = line(ui, name, 12.0, color, area.width() - 8.0 - gap - mark.size().x);
        let left = area.center().x - (name.size().x + gap + mark.size().x) / 2.0;
        let middle = (picture.bottom() + area.bottom()) / 2.0;
        put(&name, left, middle);
        put(&mark, left + name.size().x + gap, middle);
        return;
    }
    let (left, right) = (picture.right() + 10.0, area.right() - 6.0);
    let middle = area.center().y;
    if view.side < 60.0 {
        let mark = line(ui, format!("{sign}{}", extra(item)), 12.0, hue, right - left);
        let name = line(ui, name, 13.0, color, right - left - gap - mark.size().x);
        put(&name, left, middle);
        put(&mark, right - mark.size().x, middle);
    } else {
        put(&line(ui, name, 13.5, color, right - left), left, middle - 21.0);
        put(&line(ui, taken(&item.media), 12.0, faint, right - left), left, middle);
        put(&line(ui, status + &extra(item), 12.0, hue, right - left), left, middle + 21.0);
    }
}

impl App {
    // ------------------------------------------------------------ 選取

    /// 選取主畫面的這個片段；播放頭會跟過去。
    pub(super) fn select(&mut self, index: usize) {
        self.pick = None;
        self.show_item(index);
    }

    /// 播放頭來到這個片段。其他軌道上選取的東西不變。
    pub(super) fn show_item(&mut self, index: usize) {
        self.look_at(index);
        self.selected = BTreeSet::from([index]);
        self.list.anchor = index;
        self.list.reveal = true;
    }

    /// 換成看這個片段。正在點選主體位置的話就不算了，免得點到別張。
    fn look_at(&mut self, index: usize) {
        self.current = index;
        self.viewer.picking = false;
        self.timeline.parked = false;
        // 播放中挑的片段留著，不會被播放頭蓋掉。
        self.timeline.looking = self.player.is_playing();
    }

    /// 從起點選到這張。add 是保留原本已經選取的照片。
    fn select_to(&mut self, index: usize, add: bool) {
        self.pick = None;
        let ends = (self.list.anchor.min(index), self.list.anchor.max(index));
        if !add {
            self.selected.clear();
        }
        self.selected.extend(self.listed().into_iter().filter(|index| (ends.0..=ends.1).contains(index)));
        self.look_at(index);
        self.list.reveal = true;
    }

    pub(super) fn select_all(&mut self) {
        self.pick = None;
        self.selected = self.listed().into_iter().collect();
        self.follow_pick();
    }

    /// 在片段上按下滑鼠。按住 Shift 是連續選取；Ctrl 等放開才切換。
    pub(super) fn press_item(&mut self, index: usize, modifiers: Modifiers) {
        if modifiers.shift {
            self.select_to(index, modifiers.command);
        } else if !modifiers.command {
            if self.pick.is_none() && self.selected.contains(&index) {
                self.look_at(index); // 其他選到的等放開再說，才能一次拖好幾張。
            } else {
                self.select(index);
            }
        }
    }

    /// 在片段上按一下，沒有拖曳。
    pub(super) fn click_item(&mut self, index: usize, modifiers: Modifiers) {
        if modifiers.shift {
            return;
        }
        if !modifiers.command {
            return self.select(index);
        }
        self.pick = None;
        if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
        self.look_at(index);
        self.list.anchor = index;
    }

    /// 開始拖曳這個片段。選到的會一起搬；拖的是沒選到的，就只搬它。
    pub(super) fn lift_item(&mut self, index: usize) {
        self.pick = None;
        if self.selected.contains(&index) {
            self.look_at(index);
        } else {
            self.show_item(index);
        }
    }

    pub(super) fn after_change_of_items(&mut self) {
        self.current = self.current.min(self.document.items.len().saturating_sub(1));
        self.selected.retain(|&index| index < self.document.items.len());
        if self.selected.is_empty() && !self.document.items.is_empty() {
            self.selected.insert(self.current);
        }
        self.list.anchor = self.current;
        self.list.reveal = true;
    }

    /// 片段增減或換了順序之後，目前這張和選取的仍然是同樣那幾個。
    pub(super) fn keep_selection<T>(&mut self, change: impl FnOnce(&mut Self) -> T) -> T {
        let ids = |app: &Self| -> Vec<u64> { app.document.items.iter().map(|item| item.id).collect() };
        let before = ids(self);
        let result = change(self);
        let after = ids(self);
        if before != after {
            let places: HashMap<u64, usize> = after.into_iter().zip(0..).collect();
            let place = |index: usize| places.get(before.get(index)?).copied();
            self.selected = self.selected.iter().filter_map(|&index| place(index)).collect();
            self.current = place(self.current).unwrap_or(self.current);
            self.after_change_of_items();
        }
        result
    }

    /// 只有一個片段變了或是回來了就跳到那裡，才看得到復原了什麼。
    pub(super) fn show_change(&mut self, before: &[Item]) {
        let old: HashMap<u64, &Item> = before.iter().map(|item| (item.id, item)).collect();
        let mut changed = (0..self.document.items.len()).filter(|&index| {
            let item = &self.document.items[index];
            old.get(&item.id).is_none_or(|&old| old != item)
        });
        if let (Some(index), None) = (changed.next(), changed.next()) {
            self.select(index);
        }
    }

    // ------------------------------------------------------------ 動作

    pub(super) fn remove_selected(&mut self) {
        let mut index = 0;
        self.document.items.retain(|_| {
            index += 1;
            !self.selected.contains(&(index - 1))
        });
        self.current = self.selected.first().copied().unwrap_or(0);
        self.selected.clear();
        self.after_change_of_items();
    }

    /// 主畫面全部拿掉，不管清單上現在列出哪幾張。
    pub(super) fn clear_items(&mut self) {
        self.pick = None;
        self.selected = (0..self.document.items.len()).collect();
        self.remove_selected();
    }

    pub(super) fn next_review(&mut self) -> bool {
        let count = self.document.items.len();
        let next = (1..=count)
            .map(|step| (self.current + step) % count)
            .find(|&index| self.document.items[index].needs_review());
        match next {
            Some(index) => {
                self.select(index);
                self.follow_pick();
            }
            None => self.status = "沒有需要檢查的片段".into(),
        }
        next.is_some()
    }

    /// 目前這張需要檢查，而且已經有圓可以確認。
    pub(super) fn can_mark_ok(&self) -> bool {
        self.document.items.get(self.current).is_some_and(|item| item.needs_review() && item.shot.found.is_some())
    }

    pub(super) fn mark_ok(&mut self) {
        if !self.can_mark_ok() {
            return;
        }
        if let Some(found) = &mut self.document.items[self.current].shot.found {
            found.confidence = 1.0;
        }
        if !self.next_review() {
            self.status = REVIEWED.into();
        }
    }

    /// 選取的片段裡，需要檢查而且已經有圓可以確認的。
    fn unsure(&self) -> Vec<usize> {
        let unsure = |index: &&usize| {
            self.document.items.get(**index).is_some_and(|item| item.needs_review() && item.shot.found.is_some())
        };
        self.selected.iter().filter(unsure).copied().collect()
    }

    /// 選取的都標記沒問題；只有一張時和按 F4 一樣，接著看下一張。
    fn mark_selected_ok(&mut self) {
        for index in self.unsure() {
            if let Some(found) = &mut self.document.items[index].shot.found {
                found.confidence = 1.0;
            }
        }
        if !self.document.items.iter().any(Item::needs_review) {
            self.status = REVIEWED.into();
        } else if self.selected.len() == 1 {
            self.next_review();
        }
    }

    /// 選取的檔案，同一個資料夾只留一個：一個資料夾開一個視窗就好。
    fn selected_files(&self) -> Vec<Arc<PathBuf>> {
        let mut files: Vec<Arc<PathBuf>> = Vec::new();
        for item in self.selected.iter().filter_map(|&index| self.document.items.get(index)) {
            if !files.iter().any(|file| file.parent() == item.media.path.parent()) {
                files.push(item.media.path.clone());
            }
        }
        files
    }

    /// 重新偵測這些照片，以它們共同的半徑互相校正。
    pub(super) fn detect_again(&mut self, indexes: &BTreeSet<usize>) {
        let mut searches: Vec<Search> = Vec::new();
        for &index in indexes {
            // 影片找的是現在看到的那一格，和「點選主體位置」一樣；播放頭不在上面的就是它的第一格。
            let time = self.moment_of(index);
            if let Some(Item { id, media, .. }) = self.document.items.get(index) {
                searches.push(Search { id: *id, path: media.path.clone(), name: media.name.clone(), time });
            }
        }
        if !searches.is_empty() {
            self.history.commit(&self.document);
            let cancel = self.start("偵測圓鏡");
            tasks::detect_again(self.outbox.clone(), self.ffmpeg.clone(), searches, cancel);
        }
    }

    pub(super) fn use_detected(&mut self, results: Vec<(u64, Option<Found>)>) {
        self.busy = None;
        self.history.commit(&self.document);
        let (mut done, mut missed) = (0, 0);
        for (id, found) in results {
            match (self.document.item_mut(id), found) {
                (Some(item), Some(found)) => {
                    item.shot.found = Some(found);
                    item.shot.whole = false;
                    done += 1;
                }
                (Some(_), None) => missed += 1, // 找不到就留著原本的圓。
                (None, _) => {}
            }
        }
        self.history.commit(&self.document);
        self.say(format!("偵測圓鏡：{done} 個片段已對齊"));
        self.mention_doubtful();
        if missed > 0 {
            self.say_more(format!("有 {missed} 個找不到主體，維持原樣；可重試偵測，影片可先換到有主體的畫格"));
        }
    }

    /// 方向鍵、Home、End 與換頁鍵移動目前這張；按住 Shift 會連續選取。
    pub(super) fn photo_shortcuts(&mut self, ui: &Ui) {
        let listed = self.listed();
        let Some(last) = listed.len().checked_sub(1) else {
            return;
        };
        let here = listed.iter().position(|&index| index == self.current).unwrap_or(0);
        let columns = self.list.columns.max(1);
        let page = columns * self.list.rows.max(1);
        // 最後一列沒有排滿時，往下可以走到最後一張。
        let down = if here / columns < last / columns { (here + columns).min(last) } else { here };
        let up = if here >= columns { here - columns } else { here };
        let moves = [
            (Key::ArrowDown, down),
            (Key::ArrowUp, up),
            (Key::ArrowRight, (here + 1).min(last)),
            (Key::ArrowLeft, here.saturating_sub(1)),
            (Key::PageDown, (here + page).min(last)),
            (Key::PageUp, here.saturating_sub(page)),
            (Key::Home, 0),
            (Key::End, last),
        ];
        let shift = ui.input(|input| input.modifiers.shift);
        for (key, place) in moves {
            // 排成一欄時左右沒有別張，留給播放頭。
            if columns == 1 && matches!(key, Key::ArrowLeft | Key::ArrowRight) {
                continue;
            }
            if ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)) {
                if shift {
                    self.select_to(listed[place], false);
                } else {
                    self.select(listed[place]);
                }
                self.follow_pick();
            }
        }
        if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::A)) {
            self.select_all();
        }
    }

    // ------------------------------------------------------------ 檢視方式

    pub(super) fn view(&self) -> usize {
        VIEWS.iter().position(|view| view.code == self.settings.photo_view).unwrap_or(0)
    }

    pub(super) fn set_view(&mut self, index: usize) {
        if index != self.view() {
            self.settings.photo_view = VIEWS[index].code.into();
            self.save_settings();
            self.list.reveal = true;
        }
    }

    /// 清單上列出來的照片。只看需檢查的時候也留著目前這張，免得調到一半消失。
    fn listed(&self) -> Vec<usize> {
        let items = &self.document.items;
        let shown = |index: &usize| !self.review_only || *index == self.current || items[*index].needs_review();
        (0..items.len()).filter(shown).collect()
    }

    // ------------------------------------------------------------ 面板

    pub(super) fn photo_panel(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let count = self.document.items.len();
        let skipped = count - self.document.active().count();
        let mut title = format!("主畫面　{count} 個");
        if skipped > 0 {
            title += &format!("（{skipped} 個不輸出）");
        }
        let hint = "主畫面依序播放的照片與影片。\n拖曳可以調整順序，拖到時間軸的「子畫面」就會疊在主畫面上";
        egui::Sides::new().shrink_left().truncate().show(
            ui,
            |ui| ui.label(RichText::new(title).strong()).on_hover_text(hint),
            |ui| {
                self.view_choice(ui);
                self.sort_menu(ui);
            },
        );
        self.review_row(ui);
        let actions = egui::Panel::bottom("photo-actions").show_separator_line(false).frame(egui::Frame::NONE);
        actions.show(ui, |ui| self.photo_actions(ui, frame));
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.document.items.is_empty() {
                ui.centered_and_justified(|ui| ui.weak("把照片、影片或音樂拖進視窗，\n或按「加入照片與影片…」"));
            } else {
                self.photo_list(ui);
            }
        });
    }

    fn view_choice(&mut self, ui: &mut Ui) {
        let mut chosen = self.view();
        let menu = egui::ComboBox::from_id_salt("photo-view").width(96.0).selected_text(VIEWS[chosen].name);
        let menu = menu.show_ui(ui, |ui| {
            for (index, view) in VIEWS.iter().enumerate() {
                ui.selectable_value(&mut chosen, index, view.name);
            }
        });
        menu.response.accessible_name("檢視方式").on_hover_text("清單的檢視方式（Ctrl+1～Ctrl+4）");
        self.set_view(chosen);
    }

    fn sort_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("排序", |ui| {
            let some = !self.document.items.is_empty();
            let sort = ui.add_enabled(some, egui::Button::new("依拍攝時間排序"));
            if sort.on_hover_text("檔名沒有照順序時，依相機記錄的時間重排").clicked() {
                self.keep_selection(|app| app.document.sort_by_time());
                self.say("已依拍攝時間排序");
            }
            ui.checkbox(&mut self.autosort, "加入時自動排序").on_hover_text("加入照片與影片時依拍攝時間排好");
        });
    }

    /// 有信心偏低的照片時才出現。
    fn review_row(&mut self, ui: &mut Ui) {
        let doubtful = self.document.items.iter().filter(|item| item.needs_review()).count();
        if doubtful == 0 {
            if std::mem::take(&mut self.review_only) && !self.document.items.is_empty() {
                self.status = REVIEWED.into();
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let only = ui.toggle_value(&mut self.review_only, format!("⚠ 需檢查 {doubtful} 個"));
            if only.on_hover_text("只列出自動偵測信心偏低、需要看一下的片段").changed() {
                self.list.reveal = true;
            }
            if ui.button("下一個").on_hover_text("跳到下一個需檢查的片段（F3）").clicked() {
                self.next_review();
            }
            let sure = ui.add_enabled(self.can_mark_ok(), egui::Button::new("偵測沒問題"));
            if sure.on_hover_text("目前這個片段的圓沒問題，標記後跳到下一個（F4）").clicked() {
                self.mark_ok();
            }
        });
    }

    fn photo_list(&mut self, ui: &mut Ui) {
        let view = &VIEWS[self.view()];
        let listed = self.listed();
        let count = self.document.items.len();
        egui::ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, viewport| {
            let grid = Grid::new(view, ui.available_width(), listed.len());
            let origin = ui.max_rect().min.to_vec2();
            ui.set_height(grid.height());
            self.list.columns = grid.columns;
            self.list.rows = (viewport.height() / grid.cell.y) as usize;
            // 按著滑鼠時先不捲，照片才不會從指標下面跑掉。
            if self.list.reveal && !ui.input(|input| input.pointer.any_down()) {
                self.list.reveal = false;
                if let Some(place) = listed.iter().position(|&index| index == self.current) {
                    ui.scroll_to_rect_animation(grid.cell(place).translate(origin), None, ScrollAnimation::none());
                }
            }
            let moving = DragAndDrop::has_payload_of_type::<Moving>(ui.ctx());
            // 只處理看得到的，幾百張照片也不會變慢。
            for place in grid.visible(viewport.top(), viewport.bottom()) {
                self.photo_cell(ui, grid.cell(place).translate(origin), listed[place], view, moving);
                if self.document.items.len() != count {
                    return; // 剛從右鍵選單移除了照片，編號都變了，下一格再重畫。
                }
            }
            // 只列出一部分時，看不出放開後會排在哪兩張之間。
            if moving && !self.review_only {
                self.move_photos(ui, &grid, origin);
            }
        });
    }

    fn photo_cell(&mut self, ui: &Ui, rect: Rect, index: usize, view: &View, moving: bool) {
        let id = ui.scope_id().with(self.document.items[index].id);
        // 捲動區邊緣可能只露出半列；無障礙節點與滑鼠都只能操作可見的部分，不能落到下方按鈕。
        let visible = rect.intersect(ui.clip_rect());
        if !visible.is_positive() {
            return;
        }
        let response = ui.interact(visible, id, Sense::click_and_drag());
        let (modifiers, pressed) = ui.input(|input| (input.modifiers, input.pointer.any_pressed()));
        if pressed && response.is_pointer_button_down_on() {
            self.press_item(index, modifiers);
            self.follow_pick();
        }
        if response.clicked() {
            self.click_item(index, modifiers);
            self.follow_pick();
        }
        // 只列出一部分時看不出真正的前後順序，不給拖。
        if response.drag_started_by(PointerButton::Primary) && !self.review_only {
            self.lift_item(index);
            DragAndDrop::set_payload(ui.ctx(), Moving);
        }

        let (chosen, item) = (self.selected.contains(&index), &self.document.items[index]);
        response.widget_info(|| {
            WidgetInfo::selected(Role::ListBoxOption, true, chosen, format!("{}. {}", index + 1, item.media.name))
        });
        let area = rect.shrink(1.0);
        let visuals = ui.visuals();
        if chosen {
            ui.painter().rect_filled(area, 4.0, visuals.selection.bg_fill.gamma_multiply(0.55));
        } else if response.hovered() && !moving {
            ui.painter().rect_filled(area, 4.0, visuals.widgets.hovered.weak_bg_fill);
        }
        if index == self.current {
            ui.painter().rect_stroke(area, 4.0, Stroke::new(1.0, YELLOW.gamma_multiply(0.7)), StrokeKind::Inside);
        }
        paint_item(ui, area, index + 1, item, view);
        if moving {
            return;
        }
        let about = format!("{}. {}\n{}\n{}{}", index + 1, item.media.name, taken(&item.media), state(item).1, extra(item));
        response.on_hover_text_at_pointer(about).context_menu(|ui| self.photo_menu(ui));
    }

    /// 拖曳中：靠近上下緣就捲動，並標出放開後會插到哪裡。
    fn move_photos(&mut self, ui: &Ui, grid: &Grid, origin: Vec2) {
        const EDGE: f32 = 40.0;
        let Some(pointer) = ui.input(|input| input.pointer.latest_pos()) else {
            return;
        };
        let window = ui.clip_rect();
        let near = window.x_range().contains(pointer.x);
        let over = if pointer.y < window.top() + EDGE {
            pointer.y - window.top() - EDGE
        } else {
            (pointer.y - window.bottom() + EDGE).max(0.0)
        };
        if near && over != 0.0 {
            // 越靠近邊緣捲得越快，拖出清單外最快。
            let pace = (over / EDGE).clamp(-2.0, 2.0) * 600.0 * ui.input(|input| input.stable_dt).min(0.1);
            ui.scroll_with_delta_animation(vec2(0.0, -pace), ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
        if !near || !window.y_range().expand(EDGE).contains(pointer.y) {
            return;
        }
        let inside = pos2(pointer.x, pointer.y.clamp(window.top(), window.bottom())) - origin;
        let (slot, ends) = grid.slot(inside);
        let place = slot - self.selected.range(..slot).count();
        if self.selected.iter().copied().eq(place..place + self.selected.len()) {
            return; // 放在這裡順序不會變，不畫線也不動作。
        }
        let ends = ends.map(|end| {
            let end = end + origin;
            pos2(end.x.clamp(window.left() + 1.5, window.right() - 1.5), end.y)
        });
        ui.painter().line_segment(ends, Stroke::new(3.0, YELLOW));
        if ui.input(|input| input.pointer.any_released()) {
            self.drop_selected(slot);
        }
    }

    /// 把選取的片段搬到第 slot 個片段前面。
    pub(super) fn drop_selected(&mut self, slot: usize) {
        let place = slot - self.selected.range(..slot).count();
        self.keep_selection(|app| app.move_selected(place));
    }

    /// 把選取的片段搬到一起，放在其他片段的第 place 個之前。
    fn move_selected(&mut self, place: usize) {
        let mut index = 0;
        let (moved, mut rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.document.items).into_iter().partition(|_| {
                index += 1;
                self.selected.contains(&(index - 1))
            });
        rest.splice(place..place, moved);
        self.document.items = rest;
    }

    /// 跟著滑鼠的縮圖或歌名，讓人知道正在搬什麼、一共幾個。
    pub(super) fn paint_dragged(&self, ui: &Ui) {
        let Some(pointer) = ui.input(|input| input.pointer.latest_pos()) else {
            return;
        };
        let painter = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, Id::unique("dragged")));
        let badge = |text: &str, place: &dyn Fn(Vec2) -> Rect| {
            let text = painter.layout_no_wrap(text.into(), FontId::proportional(12.0), Color32::BLACK);
            let area = place(text.size() + vec2(12.0, 6.0));
            painter.rect_filled(area, 8.0, YELLOW);
            painter.galley(area.min + vec2(6.0, 3.0), text, Color32::BLACK);
        };
        if let Some(music) = DragAndDrop::payload::<Dragged>(ui.ctx()) {
            badge(&format!("♪ {}", music.title), &|size| Rect::from_min_size(pointer + vec2(14.0, 10.0), size));
        }
        let moving = DragAndDrop::has_payload_of_type::<Moving>(ui.ctx());
        if let Some(item) = self.document.items.get(self.current).filter(|_| moving) {
            let area = Rect::from_min_size(pointer + vec2(14.0, 10.0), Vec2::splat(56.0));
            paint_picture(&painter, area, item, Color32::from_white_alpha(210));
            if self.selected.len() > 1 {
                let text = format!("{} 個", self.selected.len());
                badge(&text, &|size| Align2::CENTER_CENTER.anchor_size(area.right_top(), size));
            }
        }
    }

    /// 右鍵選單，對選取的片段有效。
    pub(super) fn photo_menu(&mut self, ui: &mut Ui) {
        let count = self.selected.len();
        let these = if count > 1 { format!("這 {count} 個") } else { "這個".into() };
        if ui.button(format!("重新偵測{these}")).clicked() {
            self.detect_again(&self.selected.clone());
        }
        let sure = if count > 1 { egui::Button::new(format!("{these}偵測沒問題")) } else { egui::Button::new("偵測沒問題").shortcut_text("F4") };
        if ui.add_enabled(!self.unsure().is_empty(), sure).clicked() {
            self.mark_selected_ok();
        }
        // 有的輸出、有的不輸出時沒有打勾，按一下就全部不輸出。
        let mut chosen = self.selected.iter().filter_map(|&index| self.document.items.get(index)).peekable();
        let mut skip = chosen.peek().is_some() && chosen.all(|item| item.shot.skip);
        if ui.checkbox(&mut skip, "不輸出").clicked() {
            self.edit_selected(|item| item.shot.skip = skip);
            ui.close();
        }
        ui.separator();
        if ui.button("在檔案總管中顯示").clicked() {
            const MOST: usize = 5;
            let files = self.selected_files();
            files.iter().take(MOST).for_each(|file| open_with_system(file, true));
            if files.len() > MOST {
                self.say(format!("選取的檔案在 {} 個資料夾，只打開前 {MOST} 個", files.len()));
            }
        }
        if ui.add(egui::Button::new("全選").shortcut_text("Ctrl+A")).clicked() {
            self.select_all();
        }
        ui.separator();
        if ui.add(egui::Button::new(format!("移除{these}")).shortcut_text("Delete")).clicked() {
            self.remove_selected();
        }
    }

    // ------------------------------------------------------------ 選取的片段

    pub(super) fn edit_selected(&mut self, change: impl Fn(&mut Item)) {
        for &index in &self.selected {
            if let Some(item) = self.document.items.get_mut(index) {
                change(item);
            }
        }
    }

    fn photo_actions(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        ui.add_space(4.0);
        let some = !self.document.items.is_empty();
        let wide = |ui: &mut Ui, enabled: bool, text: &str, hint: &str| {
            let button = egui::Button::new(text).truncate().min_size(vec2(ui.available_width(), 0.0));
            ui.add_enabled(enabled, button).on_hover_text(hint).clicked()
        };
        ui.columns(2, |columns| {
            let [left, right] = columns else {
                return;
            };
            if wide(left, true, "加入照片與影片…", "也可以把檔案或整個資料夾拖進視窗") {
                self.pick_photos(frame);
            }
            if wide(right, !self.selected.is_empty(), "偵測圓鏡", "只偵測選取的片段；成功才啟用對齊，找不到或取消維持原樣，可以復原") {
                self.detect_again(&self.selected.clone());
            }
        });
        if wide(ui, some, "全部偵測圓鏡", "偵測全部片段；手動調過的也會換成新的結果，找不到或取消維持原樣，可以復原") {
            self.detect_again(&(0..self.document.items.len()).collect());
        }
        ui.add_space(4.0);
    }
}

#[cfg(test)]
impl App {
    /// 目前這張與所有選取的照片。
    pub fn chosen(&self) -> (usize, Vec<usize>) {
        (self.current, self.selected.iter().copied().collect())
    }

    pub fn files_to_show(&self) -> Vec<Arc<PathBuf>> {
        self.selected_files()
    }

    pub fn undo_name(&self) -> Option<&'static str> {
        self.history.undo_name(&self.document)
    }
}
