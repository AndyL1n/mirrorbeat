//! 錄製說明文件用的畫面，由 scripts/make_media.py 啟動；照片與音樂也是它產生的。
//!
//! 每一段動圖是一個資料夾：依序的 PNG，以及 frames.tsv 裡每張停幾格與上方的說明文字。

use super::{settle, wait, window, Folder, Window};
use crate::{app::App, player::advance};
use eframe::egui::{pos2, vec2, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Role, TouchPhase, Vec2};
use egui_kittest::kittest::Queryable;
use mirrorbeat::alignment::Size;
use std::{env, fs, path::PathBuf, thread, time::Duration};

/// 每秒幾格，和 make_media.py 的一樣。
const RATE: f64 = 12.0;

struct Reel {
    window: Window,
    media: PathBuf,
    folder: PathBuf,
    frames: String,
    count: usize,
    text: &'static str,
    pointer: Pos2,
    _files: Folder,
}

impl Reel {
    fn new(name: &str, filled: bool) -> Self {
        let media = PathBuf::from(env::var_os("MIRRORBEAT_MEDIA").expect("請用 scripts/make_media.py 執行"));
        let folder = media.join(name);
        fs::create_dir_all(&folder).unwrap();
        let files = Folder::new(name);
        let mut window = window(&files);
        window.set_size([1200.0, 800.0].into());
        settle(&mut window);
        let pointer = pos2(640.0, 400.0);
        let mut reel = Self { window, media, folder, frames: String::new(), count: 0, text: "", pointer, _files: files };
        reel.app().document_mut().setup.canvas = Size { width: 720, height: 1280 };
        settle(&mut reel.window);
        if filled {
            reel.import_photos();
            reel.detect_photos();
            reel.import_music();
        }
        reel
    }

    fn app(&mut self) -> &mut App {
        self.window.state_mut()
    }

    fn import_photos(&mut self) {
        let photos = (1..=8).map(|index| self.media.join(format!("photo_{index:02}.jpg"))).collect();
        self.app().open_files(photos);
        wait(&mut self.window, "照片", |app| !app.is_busy());
        settle(&mut self.window);
    }

    fn open_music(&mut self) {
        let song = self.media.join("demo-song.wav");
        self.app().open_files(vec![song]);
        wait(&mut self.window, "波形", App::is_trimming);
        settle(&mut self.window);
    }

    fn detect_photos(&mut self) {
        self.window.get_by_label("全部偵測圓鏡").click();
        wait(&mut self.window, "偵測圓鏡", |app| !app.is_busy());
        settle(&mut self.window);
    }

    fn import_music(&mut self) {
        self.open_music();
        self.window.get_by_label("加到時間軸").click();
        self.ready();
    }

    fn ready(&mut self) {
        wait(&mut self.window, "可以播放", |app| !app.is_busy() && app.is_playable());
        settle(&mut self.window);
    }

    fn shot(&mut self, hold: usize) {
        self.window.render().unwrap().save(self.folder.join(format!("{:04}.png", self.count))).unwrap();
        self.frames += &format!("{hold}\t{}\n", self.text);
        self.count += 1;
        fs::write(self.folder.join("frames.tsv"), &self.frames).unwrap();
    }

    fn say(&mut self, text: &'static str) {
        self.text = text;
        self.shot(14);
    }

    fn go(&mut self, to: Pos2) {
        let from = self.pointer;
        for step in 1..=7 {
            let rest = 1.0 - step as f32 / 7.0;
            self.pointer = from + (to - from) * (1.0 - rest * rest);
            self.window.hover_at(self.pointer);
            self.window.step();
            self.shot(1);
        }
    }

    fn click(&mut self, place: Pos2) {
        self.go(place);
        self.window.drag_at(place);
        self.window.step();
        self.shot(2);
        self.window.drop_at(place);
        settle(&mut self.window);
        self.shot(6);
    }

    fn press(&mut self, label: &str) {
        let place = self.window.get_by_label(label).rect().center();
        self.click(place);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.go(from);
        self.window.drag_at(from);
        self.window.step();
        self.shot(2);
        for step in 1..=10 {
            self.pointer = from + (to - from) * (step as f32 / 10.0);
            self.window.hover_at(self.pointer);
            self.window.run_steps(2);
            thread::sleep(Duration::from_millis(40));
            self.window.step();
            self.shot(1);
        }
        self.window.drop_at(to);
        settle(&mut self.window);
        self.shot(6);
    }

    fn move_by(&mut self, from: Pos2, way: Vec2) {
        self.drag(from, from + way);
    }

    fn spot(&self, lane: &str, time: f64) -> Pos2 {
        self.window.state().spot(lane, time)
    }

    fn play(&mut self, seconds: f64) {
        for _ in 0..(seconds * RATE) as usize {
            advance(1.0 / RATE);
            self.window.run_steps(2);
            thread::sleep(Duration::from_millis(25));
            self.window.step();
            self.shot(1);
        }
    }
}

fn add_photos() {
    let mut reel = Reel::new("01-add-photos", false);
    reel.say("① 把照片或影片拖進視窗，也可以按「選擇照片與影片…」");
    let place = reel.window.get_by_label("選擇照片與影片…").rect().center();
    reel.go(place);
    reel.import_photos();
    reel.say("② 依拍攝時間排好，保留原圖取景，不自動偵測或對齊");
    reel.shot(10);
    reel.text = "③ 在時間軸上拖曳就能換順序";
    let (from, to) = (reel.spot("主畫面", 0.4), reel.spot("主畫面", 2.6));
    reel.drag(from, to);
    reel.shot(10);
}

fn align() {
    let mut reel = Reel::new("02-align", false);
    reel.import_photos();
    reel.say("① 新素材是原圖／未對齊，等比完整放進畫布");
    let button = reel.window.get_by_label("全部偵測圓鏡").rect().center();
    reel.go(button);
    reel.detect_photos();
    reel.import_music();
    reel.say("② 主動按「偵測圓鏡」，成功的片段才啟用對齊");
    let center = reel.window.state().output_center();
    reel.say("右邊是成品：拖曳青色的圓，所有照片都會對齊到這裡");
    reel.move_by(center, vec2(26.0, 40.0));
    reel.text = "滾輪改變大小；靠近中線時會自動吸住";
    let before = reel.app().document_mut().setup.target.radius;
    // 四格剛好停在 100%（原始像素）。
    for _ in 0..4 {
        // 放開滑鼠後指標就不在視窗裡了，要先移回來，滾輪才有對象。
        reel.window.hover_at(reel.pointer);
        reel.window.event(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, -1.0),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: MouseWheelSource::Unknown,
        });
        settle(&mut reel.window);
        reel.shot(2);
    }
    assert!(reel.app().document_mut().setup.target.radius < before, "滾輪沒有改變大小");
    let center = reel.window.state().output_center();
    reel.move_by(center, vec2(-23.0, -20.0));
    reel.shot(10);
}

fn music() {
    let mut reel = Reel::new("03-music", false);
    reel.import_photos();
    reel.open_music();
    reel.say("① 在波形上拖曳，選出要用的一段");
    let area = reel.window.get_by_label("波形").rect();
    let at = |share: f32| pos2(area.left() + area.width() * share, area.center().y);
    reel.drag(at(0.2), at(0.6));
    reel.text = "② 拖曳兩端可以微調，滾輪可以放大";
    reel.drag(at(0.6), at(0.7));
    reel.text = "③ 按「加到時間軸」，拍點會自動分析好";
    let place = reel.window.get_by_label("加到時間軸").rect().center();
    reel.go(place);
    reel.window.get_by_label("加到時間軸").click();
    reel.ready();
    reel.shot(18);
}

fn live() {
    let mut reel = Reel::new("04-live-preview", true);
    {
        let effects = &mut reel.app().document_mut().setup.effects;
        effects.on = true;
        effects.transition_on = true;
        effects.transition = mirrorbeat::fx::Transition::Slide;
    }
    settle(&mut reel.window);
    reel.say("按 Space 播放：照片、效果和音樂一起預覽");
    reel.window.key_press(Key::Space);
    reel.window.run_steps(2);
    reel.play(5.0);
}

fn text() {
    let mut reel = Reel::new("05-text", true);
    reel.say("① 按「文字」軌的 ＋，在播放頭的位置加入標題");
    reel.press("加入標題");
    for letter in "CITY WALK".chars() {
        reel.window.event(Event::Text(letter.into()));
        reel.window.run_steps(3);
        reel.shot(1);
    }
    reel.window.key_press(Key::Escape);
    settle(&mut reel.window);
    reel.text = "② 在軌道上拖曳，決定什麼時候出現";
    let (from, to) = (reel.spot("文字", 0.8), reel.spot("文字", 2.8));
    reel.drag(from, to);
    reel.shot(12);
}

fn export() {
    let mut reel = Reel::new("06-export", true);
    reel.app().document_mut().setup.canvas = Size { width: 2160, height: 3840 };
    settle(&mut reel.window);
    reel.say("按「輸出影片」，選好存檔的位置");
    let place = reel.window.get_by_label("輸出影片").rect().center();
    reel.go(place);
    let (program, output) = (mirrorbeat::ffmpeg::find().unwrap(), reel.folder.join("export.mp4"));
    reel.app().export_to(program, output).unwrap();
    thread::sleep(Duration::from_millis(400));
    reel.text = "進度視窗會顯示剩餘時間，隨時可以取消";
    while reel.count < 90 {
        reel.window.run_steps(2);
        if !reel.window.state().is_busy() {
            return; // 完成的視窗有這台電腦的路徑，不能錄。
        }
        reel.shot(1);
        thread::sleep(Duration::from_millis(100));
    }
}

fn library() {
    let mut reel = Reel::new("07-library", false);
    reel.import_photos();
    reel.open_music();
    reel.window.get_by_label("只存到素材庫").click();
    wait(&mut reel.window, "存檔", |app| !app.is_busy() && !app.is_trimming());
    settle(&mut reel.window);
    reel.say("匯入過的音樂都在「音樂素材庫」");
    reel.press("音樂素材庫");
    let row = |reel: &Reel| reel.window.get_by_role_and_label(Role::TreeItem, "demo-song").rect().center();
    reel.text = "把歌拖到音樂軌上，放開就開始用";
    let (from, to) = (row(&reel), reel.spot("新的音樂", 0.0) + vec2(3.0, 0.0));
    reel.drag(from, to);
    reel.ready();
    reel.shot(14);
}

fn timeline() {
    let mut reel = Reel::new("08-timeline", true);
    reel.app().document_mut().setup.fit = false;
    settle(&mut reel.window);
    reel.say("① 拖曳片段的邊緣改變長度，會吸在拍點上");
    let place = reel.spot("主畫面", 0.5);
    reel.click(place);
    let end = reel.window.get_by_role_and_label(Role::Splitter, "主畫面 1. photo_01.jpg的結尾").rect().center();
    let second = reel.spot("主畫面", 1.0).x - reel.spot("主畫面", 0.0).x;
    reel.move_by(end, vec2(second * 1.05, 0.0));
    reel.text = "② 拖到上面的軌道，就疊成子畫面";
    let (from, to) = (reel.spot("主畫面", 2.6), reel.spot("新的子畫面", 4.0));
    reel.drag(from, to);
    reel.text = "③ 音樂也能搬動和裁切，按 S 在播放頭分割";
    let place = reel.spot("音樂", 6.1);
    reel.click(place);
    reel.window.key_press(Key::S);
    settle(&mut reel.window);
    reel.shot(16);
}

fn overview() {
    let mut reel = Reel::new("overview", true);
    reel.window.set_size([1440.0, 900.0].into());
    {
        let document = reel.app().document_mut();
        (document.setup.fit, document.setup.beats_per_photo) = (false, 5);
        document.titles_mut().push(mirrorbeat::overlay::Title { text: "CITY WALK".into(), seconds: 6.0, ..Default::default() });
    }
    settle(&mut reel.window);
    let (from, to) = (reel.spot("主畫面", 6.4), reel.spot("新的子畫面", 3.0));
    reel.drag(from, to);
    let layer = &mut reel.app().document_mut().covers[0].layer;
    (layer.x, layer.y, layer.width) = (0.74, 0.84, 0.42);
    let place = reel.spot("主畫面", 3.6);
    reel.click(place);
    reel.window.hover_at(pos2(2000.0, 2000.0));
    settle(&mut reel.window);
    reel.shot(1);
}

fn result() {
    let mut reel = Reel::new("result", true);
    {
        let document = reel.app().document_mut();
        document.setup.effects.on = true;
        (document.setup.fit, document.setup.beats_per_photo) = (false, 1);
        document.titles_mut().push(mirrorbeat::overlay::Title { text: "CITY WALK".into(), ..Default::default() });
    }
    settle(&mut reel.window);
    let (program, output) = (mirrorbeat::ffmpeg::find().unwrap(), reel.folder.join("result.mp4"));
    reel.app().export_to(program, output).unwrap();
    wait(&mut reel.window, "輸出", |app| !app.is_busy());
}

#[test]
#[ignore = "只在更新說明文件的圖片時執行"]
fn record_the_documentation() {
    let wanted = env::var("MIRRORBEAT_ONLY").unwrap_or_default();
    let jobs: [(&str, fn()); 10] = [
        ("overview", overview),
        ("result", result),
        ("01-add-photos", add_photos),
        ("02-align", align),
        ("03-music", music),
        ("04-live-preview", live),
        ("05-text", text),
        ("06-export", export),
        ("07-library", library),
        ("08-timeline", timeline),
    ];
    for (name, job) in jobs {
        if wanted.is_empty() || wanted.split(',').any(|wanted| wanted == name) {
            job();
        }
    }
}
