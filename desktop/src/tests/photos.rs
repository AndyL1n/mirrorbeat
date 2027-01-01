//! 照片面板、版面與選單。

use super::{drag, press, settle, shot, wait, window, Folder, Window};
use crate::settings::Settings;
use eframe::egui::{pos2, vec2, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Role, TouchPhase};
use egui_kittest::kittest::Queryable;
use mirrorbeat::{
    alignment::Circle,
    detect::{Found, Method},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const VIEWS: [(Key, &str); 4] =
    [(Key::Num1, "list"), (Key::Num2, "compact"), (Key::Num3, "grid_s"), (Key::Num4, "grid_l")];

/// 很多張小照片，主體圓換成已知的位置。
fn fill(window: &mut Window, folder: &Path, count: usize) {
    let files = (0..count).map(|index| {
        let shade = (index * 37 % 200) as u8;
        let picture = image::RgbImage::from_fn(240, 180, |x, y| {
            if (x as f32 - 120.0).hypot(y as f32 - 90.0) < 60.0 {
                image::Rgb([230, 200 - shade / 2, 170])
            } else {
                image::Rgb([shade, 90, 200 - shade])
            }
        });
        let path = folder.join(format!("照片 {index:03}.png"));
        picture.save(&path).unwrap();
        path
    });
    window.state_mut().open_files(files.collect());
    wait(window, "照片", |app| !app.is_busy());
    for item in &mut window.state_mut().document_mut().items {
        let circle = Circle { x: 120.0, y: 90.0, radius: 60.0 };
        item.shot.found = Some(Found { circle, method: Method::Manual, confidence: 1.0 });
        item.shot.whole = false;
    }
    settle(window);
    assert_eq!(order(window), (0..count).collect::<Vec<_>>());
}

/// 高一點的視窗，清單一次看得到好幾張。
fn tall(folder: &Folder) -> Window {
    let mut window = window(folder);
    window.set_size(vec2(1440.0, 1400.0));
    window
}

/// 每張照片原本的編號，依目前的順序。
fn order(window: &Window) -> Vec<usize> {
    let items = &window.state().document().items;
    items.iter().map(|item| item.media.name[7..10].parse().unwrap()).collect()
}

/// 清單上第幾張的位置；沒有畫出來就是 None。
fn seen(window: &Window, place: usize) -> Option<Rect> {
    let name = &window.state().document().items[place].media.name;
    window.query_by_label(&format!("{}. {name}", place + 1)).map(|node| node.rect())
}

fn wheel(window: &mut Window, at: Pos2, ticks: f32) {
    window.hover_at(at);
    window.event(Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, ticks),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: MouseWheelSource::Unknown,
    });
    settle(window);
}

fn cell(window: &Window, place: usize) -> Rect {
    seen(window, place).unwrap_or_else(|| panic!("看不到第 {} 張", place + 1))
}

#[test]
fn photos_can_be_dragged_in_every_view() {
    let folder = Folder::new("drag");
    let mut window = tall(&folder);
    fill(&mut window, &folder.0, 6);
    let original = order(&window);
    for (key, code) in VIEWS {
        press(&mut window, key);
        settle(&mut window);
        assert_eq!(window.state().settings().photo_view, code);
        shot(&mut window, &format!("view-{code}"));
        for (from, to, share, place) in [(0, 1, 0.95, 1), (0, 2, 0.95, 2), (3, 1, 0.05, 1)] {
            let (start, end) = (cell(&window, from), cell(&window, to));
            let point = if code.starts_with("grid") {
                pos2(end.left() + end.width() * share, end.center().y)
            } else {
                pos2(end.center().x, end.top() + end.height() * share)
            };
            drag(&mut window, start.center(), point);
            let mut expected = original.clone();
            let moved = expected.remove(from);
            expected.insert(place, moved);
            assert_eq!(order(&window), expected, "{code}：第 {from} 張拖到第 {to} 張");
            assert_eq!(window.state().chosen(), (place, vec![place]), "拖過去的照片仍然是選取的");
            assert_eq!(window.state().undo_name(), Some("調整順序"));
            press(&mut window, Key::Z);
            assert_eq!(order(&window), original);
        }
    }
}

#[test]
fn several_photos_move_together() {
    let folder = Folder::new("move");
    let mut window = tall(&folder);
    fill(&mut window, &folder.0, 40);
    let original = order(&window);
    press(&mut window, Key::Num2);

    // 選兩張不相鄰的，從其中一張拖：放下後排在一起，前後順序不變。
    window.get_by_label("2. 照片 001.png").click();
    window.run_steps(2);
    window.get_by_label("5. 照片 004.png").click_modifiers(Modifiers::COMMAND);
    window.run_steps(2);
    assert_eq!(window.state().chosen(), (4, vec![1, 4]));
    let below = |window: &Window, place| cell(window, place).center_bottom() - vec2(0.0, 3.0);
    let (from, to) = (cell(&window, 1).center(), below(&window, 7));
    window.hover_at(from);
    window.drag_at(from);
    window.hover_at(to);
    window.run_steps(3);
    shot(&mut window, "drag-two");
    window.drop_at(to);
    settle(&mut window);
    assert_eq!(order(&window)[..10], [0, 2, 3, 5, 6, 7, 1, 4, 8, 9]);
    assert_eq!(window.state().chosen(), (6, vec![6, 7]));
    press(&mut window, Key::Z);
    assert_eq!(order(&window), original);
    assert_eq!(window.state().chosen(), (1, vec![1, 4]));

    // 放回原來的位置、按 Esc 取消，都不算做了一步。
    let name = window.state().undo_name();
    window.get_by_label("4. 照片 003.png").click();
    window.run_steps(2);
    let (from, to) = (cell(&window, 3).center(), below(&window, 3));
    drag(&mut window, from, to);
    assert_eq!((order(&window), window.state().undo_name()), (original.clone(), name));
    window.drag_at(from);
    window.hover_at(cell(&window, 8).center());
    window.run_steps(2);
    window.key_press(Key::Escape);
    window.run_steps(2);
    window.drop_at(cell(&window, 8).center());
    settle(&mut window);
    assert_eq!((order(&window), window.state().undo_name()), (original.clone(), name));

    // 拖到下緣停住，清單會自己往下捲，放得到原本看不到的位置。
    assert!(seen(&window, 30).is_none());
    let from = cell(&window, 0).center();
    let edge = pos2(from.x, window.get_by_label("加入照片與影片…").rect().top() - 12.0);
    window.drag_at(from);
    window.hover_at(edge);
    for _ in 0..400 {
        window.step();
    }
    assert!(seen(&window, 39).is_some() && seen(&window, 0).is_none());
    window.drop_at(edge);
    settle(&mut window);
    assert_eq!((order(&window)[39], window.state().chosen()), (0, (39, vec![39])));
    press(&mut window, Key::Z);
    assert_eq!(order(&window), original);
}

#[test]
fn keys_and_clicks_choose_photos() {
    let folder = Folder::new("keys");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 40);
    let chosen = |window: &Window| window.state().chosen();
    let key = |window: &mut Window, modifiers, key| {
        window.key_press_modifiers(modifiers, key);
        window.run_steps(4);
    };
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);

    // 清單：上下移動，左右不動，一定捲到看得見。
    key(&mut window, none, Key::End);
    assert!(chosen(&window) == (39, vec![39]) && seen(&window, 39).is_some() && seen(&window, 0).is_none());
    key(&mut window, none, Key::ArrowDown);
    assert_eq!(chosen(&window).0, 39);
    key(&mut window, none, Key::Home);
    assert!(chosen(&window) == (0, vec![0]) && seen(&window, 0).is_some());
    for _ in 0..3 {
        key(&mut window, none, Key::ArrowDown);
    }
    key(&mut window, none, Key::ArrowRight);
    assert_eq!(chosen(&window), (3, vec![3]));
    key(&mut window, shift, Key::ArrowDown);
    key(&mut window, shift, Key::ArrowDown);
    assert_eq!(chosen(&window), (5, vec![3, 4, 5]));
    key(&mut window, shift, Key::ArrowUp);
    assert_eq!(chosen(&window), (4, vec![3, 4]));
    key(&mut window, none, Key::PageDown);
    assert!(chosen(&window).0 > 6);
    key(&mut window, Modifiers::COMMAND, Key::A);
    assert_eq!(chosen(&window).1.len(), 40);

    // 格狀：左右一張、上下一列。
    press(&mut window, Key::Num3);
    key(&mut window, none, Key::Home);
    let top = cell(&window, 0).top();
    let columns = (0..40).filter(|&place| seen(&window, place).is_some_and(|area| area.top() == top)).count();
    assert!(columns >= 3, "{columns}");
    key(&mut window, none, Key::ArrowRight);
    key(&mut window, none, Key::ArrowDown);
    assert_eq!(chosen(&window), (1 + columns, vec![1 + columns]));
    key(&mut window, none, Key::ArrowLeft);
    key(&mut window, none, Key::ArrowUp);
    assert_eq!(chosen(&window), (0, vec![0]));
    key(&mut window, none, Key::End);
    assert!(chosen(&window) == (39, vec![39]) && seen(&window, 39).is_some());

    // 滑鼠：Shift 選一段，Ctrl 逐張加減，單點只留一張。
    press(&mut window, Key::Num2);
    key(&mut window, none, Key::Home);
    let click = |window: &mut Window, place: usize, modifiers| {
        window.get_by_label(&format!("{}. 照片 {place:03}.png", place + 1)).click_modifiers(modifiers);
        window.run_steps(3);
    };
    click(&mut window, 2, none);
    click(&mut window, 5, shift);
    assert_eq!(chosen(&window), (5, vec![2, 3, 4, 5]));
    click(&mut window, 3, Modifiers::COMMAND);
    assert_eq!(chosen(&window), (3, vec![2, 4, 5]));
    click(&mut window, 1, shift);
    assert_eq!(chosen(&window), (1, vec![1, 2, 3]));
    click(&mut window, 2, none);
    assert_eq!(chosen(&window), (2, vec![2]));
}

#[test]
fn doubtful_photos_are_checked_one_by_one() {
    let folder = Folder::new("review");
    let mut window = tall(&folder);
    fill(&mut window, &folder.0, 12);
    {
        let items = &mut window.state_mut().document_mut().items;
        items[4].shot.found.as_mut().unwrap().confidence = 0.2;
        items[7].shot.found = None;
        items[9].shot.found.as_mut().unwrap().confidence = 0.3;
        items[9].shot.skip = true; // 不輸出的不必檢查。
    }
    settle(&mut window);
    window.get_by_label("⚠ 需檢查 2 個").click();
    window.run_steps(3);
    shot(&mut window, "review");
    let shown = |window: &Window| (0..12).filter(|&place| seen(window, place).is_some()).collect::<Vec<_>>();
    assert_eq!(shown(&window), [0, 4, 7], "目前這張也留著");
    window.key_press(Key::F3);
    window.run_steps(3);
    assert_eq!((window.state().chosen().0, shown(&window)), (4, vec![4, 7]));

    // 只列出一部分時不能拖。
    let (from, to) = (cell(&window, 4).center(), cell(&window, 7).center_bottom() - vec2(0.0, 4.0));
    drag(&mut window, from, to);
    assert_eq!(order(&window), (0..12).collect::<Vec<_>>());

    // F4 標記沒問題就跳到下一張；沒有圓的不能用 F4 帶過。
    window.key_press(Key::F4);
    window.run_steps(3);
    assert_eq!(window.state().chosen().0, 7);
    window.key_press(Key::F4);
    window.run_steps(3);
    assert!(window.state().document().items[7].shot.found.is_none());
    assert_eq!(window.state().document().items[4].shot.found.unwrap().confidence, 1.0);
    let found = window.state().document().items[4].shot.found;
    window.state_mut().document_mut().items[7].shot.found = found;
    settle(&mut window);
    assert!(shown(&window).len() > 3, "都看完就恢復成整份清單");
}

#[test]
fn panels_collapse_and_keep_their_size() {
    let folder = Folder::new("layout");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 4);
    let stored = || Settings::in_folder(&folder.0);
    let grip = |window: &Window, name: &str| window.get_by_label(name).rect().center();
    let top = |window: &Window| window.get_by_label("時間軸的高度").rect().center().y;

    // 素材庫拖寬拖窄，收起再展開還是一樣寬，也存進設定。
    let from = grip(&window, "素材面板的寬度");
    drag(&mut window, from, from - vec2(90.0, 0.0));
    let width = grip(&window, "素材面板的寬度").x;
    assert!((width - from.x + 90.0).abs() < 2.0, "{from} → {width}");
    assert!((stored().library_width - width).abs() < 2.0);
    let split = grip(&window, "兩個預覽的分隔").x;
    press(&mut window, Key::B);
    settle(&mut window);
    assert!(window.query_by_label("加入照片與影片…").is_none() && !stored().library_open);
    shot(&mut window, "collapsed");
    press(&mut window, Key::I);
    settle(&mut window);
    assert!(!stored().inspector_open && window.query_by_label("屬性面板的寬度").is_none());
    assert!(grip(&window, "兩個預覽的分隔").x > split + 100.0, "空出來的寬度要給預覽");
    shot(&mut window, "collapsed-both");
    press(&mut window, Key::I);
    settle(&mut window);
    window.get_by_label("展開素材面板").click();
    settle(&mut window);
    assert!(stored().library_open && grip(&window, "素材面板的寬度").x == width);
    window.get_by_label("收起素材面板").click();
    settle(&mut window);
    assert!(!stored().library_open);
    press(&mut window, Key::B);
    settle(&mut window);

    // 時間軸拉高，預覽就變矮；屬性面板也能拖寬。
    let automatic = top(&window);
    let from = grip(&window, "時間軸的高度");
    drag(&mut window, from, from - vec2(0.0, 80.0));
    let high = top(&window);
    assert!((high - automatic + 80.0).abs() < 2.0, "{automatic} → {high}");
    assert!((stored().timeline_height - 330.0 - 80.0).abs() < 2.0);
    let from = grip(&window, "屬性面板的寬度");
    drag(&mut window, from, from - vec2(60.0, 0.0));
    let inspector = grip(&window, "屬性面板的寬度").x;
    assert!((inspector - from.x + 60.0).abs() < 2.0, "{from} → {inspector}");
    shot(&mut window, "tallest");

    // 視窗縮小時暫時讓出空間，放大就恢復。
    window.set_size(vec2(960.0, 600.0));
    settle(&mut window);
    let (left, right) = (grip(&window, "素材面板的寬度").x, grip(&window, "屬性面板的寬度").x);
    assert!(right - left >= 270.0 && top(&window) >= 200.0, "{left} {right}");
    shot(&mut window, "small");
    window.set_size(vec2(1440.0, 900.0));
    settle(&mut window);
    assert_eq!((top(&window), grip(&window, "素材面板的寬度").x, grip(&window, "屬性面板的寬度").x), (high, width, inspector));

    // 下次開啟還是一樣。
    drop(window);
    let mut window = self::window(&folder);
    settle(&mut window);
    window.get_by_label("捨棄").click(); // 上一個視窗沒有正常關閉，會先問要不要還原。
    settle(&mut window);
    assert_eq!((top(&window), grip(&window, "素材面板的寬度").x, grip(&window, "屬性面板的寬度").x), (high, width, inspector));
}

#[test]
fn menus_share_the_same_actions() {
    let folder = Folder::new("menus");
    let mut window = tall(&folder);
    fill(&mut window, &folder.0, 5);
    let choose = |window: &mut Window, menu: &str, item: &str| {
        window.get_by_label(menu).click();
        window.run_steps(3);
        shot(window, &format!("menu-{menu}"));
        window.get_by(|node| node.role() == Role::Button && node.label().is_some_and(|text| text.starts_with(item))).click();
        window.run_steps(3);
    };
    choose(&mut window, "檢視", "大縮圖");
    assert_eq!(window.state().settings().photo_view, "grid_l");
    choose(&mut window, "檢視", "顯示素材面板");
    assert!(!window.state().settings().library_open);
    choose(&mut window, "檢視", "顯示素材面板");
    choose(&mut window, "編輯", "選取主畫面全部片段");
    assert_eq!(window.state().chosen().1.len(), 5);
    window.get_by_label("2. 照片 001.png").click();
    window.run_steps(3);
    choose(&mut window, "編輯", "移除選取的片段");
    assert_eq!(order(&window), [0, 2, 3, 4]);
    settle(&mut window);
    choose(&mut window, "編輯", "復原：移除片段");
    assert_eq!((order(&window), window.state().chosen().0), ((0..5).collect(), 1));
    choose(&mut window, "編輯", "重做：移除片段");
    assert_eq!(order(&window), [0, 2, 3, 4]);

    // 右鍵：沒選到的先選起來，選了好幾張就一起處理。
    let right = |window: &mut Window, photo: &str| {
        window.get_by_label(photo).click_secondary();
        window.run_steps(3);
        shot(window, "menu-photo");
    };
    right(&mut window, "3. 照片 003.png");
    assert_eq!(window.state().chosen(), (2, vec![2]));
    window.get_all_by_label("不輸出").last().unwrap().click(); // 屬性面板也有一個，選單的在後面。
    window.run_steps(3);
    assert!(window.state().document().items[2].shot.skip);
    window.get_by_label("4. 照片 004.png").click_modifiers(Modifiers::COMMAND);
    window.run_steps(3);
    right(&mut window, "3. 照片 003.png");
    assert_eq!(window.state().chosen(), (2, vec![2, 3]));
    window.get_by_label_contains("移除這 2 個").click();
    window.run_steps(3);
    assert_eq!(order(&window), [0, 2]);

    // 重新偵測會換成新的結果，也可以復原。
    let method = |window: &Window| window.state().document().items[0].shot.found.unwrap().method;
    right(&mut window, "1. 照片 000.png");
    window.get_by_label("重新偵測這個").click();
    wait(&mut window, "偵測", |app| !app.is_busy());
    settle(&mut window);
    assert_ne!(method(&window), Method::Manual);
    press(&mut window, Key::Z);
    assert_eq!(method(&window), Method::Manual);

    choose(&mut window, "工具", "設定…");
    shot(&mut window, "settings");
    window.get_by_label("輸出檔名格式").click();
    window.run_steps(2);
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.event(Event::Text("旅行_yyyy".into()));
    window.run_steps(3);
    let year = window.state().settings().output_name();
    assert!(year.starts_with("旅行_20") && window.query_by_label(&format!("現在輸出會叫：{year}.mp4")).is_some());
    window.get_by_label("還原預設").click();
    window.run_steps(3);
    assert_eq!(window.state().settings().name_template, crate::settings::DEFAULT_NAME);
    window.get_by_label("完成").click();
    window.run_steps(3);
    assert!(window.query_by_label("完成").is_none());
}

#[test]
fn undo_works_while_typing_in_a_field() {
    let folder = Folder::new("typing");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 2);
    window.get_by_role_and_label(Role::Tab, "音樂").click();
    window.run_steps(2);
    window.get_by_role_and_label(Role::SpinButton, "每張").click();
    window.run_steps(3);
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.event(Event::Text("6".into()));
    window.run_steps(2);
    window.key_press(Key::Enter);
    settle(&mut window);
    assert_eq!(window.state().document().setup.step, 6.0);
    window.get_by_role_and_label(Role::SpinButton, "每張").click();
    window.run_steps(3);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().setup.step, 0.5);
    settle(&mut window);
    assert_eq!(window.state().document().setup.step, 0.5);
    // 打字時的 Delete 與方向鍵不會動到照片。
    window.key_press(Key::Delete);
    window.key_press(Key::ArrowDown);
    window.run_steps(3);
    assert_eq!((window.state().document().items.len(), window.state().chosen().0), (2, 0));
}

#[test]
fn hundreds_of_photos_stay_smooth() {
    let folder = Folder::new("many");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 400);
    for (key, code) in VIEWS {
        press(&mut window, key);
        window.key_press(Key::End);
        settle(&mut window);
        let shown = (0..400).filter(|&place| seen(&window, place).is_some()).count();
        assert!((2..80).contains(&shown), "{code} 只畫看得到的：{shown}");
        shot(&mut window, &format!("many-{code}"));
        let started = Instant::now();
        for _ in 0..60 {
            window.key_press(Key::ArrowUp);
            window.step();
        }
        let each = started.elapsed() / 60;
        println!("{code}：看得到 {shown} 張，每格 {each:?}");
        assert!(each < Duration::from_millis(60), "{code} 每格 {each:?}");
    }
}

#[test]
fn clipped_material_nodes_have_positive_bounds_in_every_view() {
    let folder = Folder::new("clipped_nodes");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 20);
    for ((key, code), height) in VIEWS.into_iter().zip([92.0, 42.0, 106.0, 180.0]) {
        window.set_size(vec2(1440.0, 900.0));
        press(&mut window, key);
        window.key_press(Key::Home);
        settle(&mut window);
        let check = |window: &Window| {
            let top = window.get_by_label("檢視方式").rect().bottom();
            let bottom = window.get_by_label("加入照片與影片…").rect().top();
            let cells: Vec<_> = (0..20).filter_map(|index| seen(window, index)).collect();
            assert!(!cells.is_empty());
            for rect in &cells {
                assert!(rect.is_positive() && rect.top() >= top && rect.bottom() <= bottom, "{code}：{rect:?}，可見區 {top}～{bottom}");
            }
            cells
        };
        let cells = check(&window);
        let partial = cells.last().unwrap().height();
        // 讓下緣落在一整列的交界；下一列即使被虛擬清單列出，也不能建立零高節點。
        if partial < height {
            window.set_size(vec2(1440.0, 900.0 - partial));
            settle(&mut window);
            check(&window);
        }
        window.key_press(Key::End);
        settle(&mut window);
        check(&window);
    }
}

#[test]
fn subjects_are_edited_on_the_previews() {
    let folder = Folder::new("previews");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 2);
    let circle = |window: &Window| window.state().document().items[0].shot.found.unwrap().circle;
    let target = |window: &Window| window.state().document().setup.target;

    // 原圖：主體在照片正中央，也就是左邊預覽的中央。
    let divider = window.get_by_label("兩個預覽的分隔").rect();
    let source = pos2((window.state().settings().library_width + 8.0 + divider.left()) / 2.0, divider.center().y);
    wheel(&mut window, source, 1.0);
    assert!((circle(&window).radius - 60.0 * 1.06).abs() < 1e-6, "{:?}", circle(&window));
    shot(&mut window, "previews");
    drag(&mut window, source, source + vec2(24.0, -30.0));
    let moved = circle(&window);
    assert!(moved.x > 121.0 && moved.y < 89.0 && (moved.radius - 63.6).abs() < 1e-6, "{moved:?}");
    press(&mut window, Key::Z);
    assert_eq!((circle(&window).x, circle(&window).y), (120.0, 90.0));

    // 成品：靠近中線會吸住，按住 Alt 不吸；滾過原始大小時停在 100%。
    let center = window.state().output_center();
    drag(&mut window, center, center + vec2(40.0, 60.0));
    let away = target(&window);
    assert!(away.x > 0.55 && away.y > 0.55, "{away:?}");
    let from = window.state().output_center();
    drag(&mut window, from, center + vec2(5.0, 40.0));
    assert!(target(&window).x == 0.5 && target(&window).y > 0.52, "只有左右靠近中線");
    window.event(Event::ModifiersChanged(Modifiers::ALT));
    let from = window.state().output_center();
    drag(&mut window, from, center + vec2(5.0, 5.0));
    window.event(Event::ModifiersChanged(Modifiers::NONE));
    let free = target(&window);
    assert!(free.x != 0.5 && free.y != 0.5 && (free.x - 0.5).abs() < 0.05, "{free:?}");
    let center = window.state().output_center();
    wheel(&mut window, center, -60.0);
    assert!((window.state().document().target_pixels().radius - circle(&window).radius).abs() < 1e-6);

    // 點選主體位置：在背景定位，一樣可以復原。
    window.get_by_label("點選主體位置").click();
    window.run_steps(3);
    window.hover_at(source);
    window.run_steps(2);
    shot(&mut window, "picking");
    window.drag_at(source);
    window.drop_at(source);
    wait(&mut window, "點選定位", |app| app.document().items[0].shot.found.unwrap().method != Method::Manual);
    assert!((circle(&window).x - 120.0).abs() < 6.0, "{:?}", circle(&window));
    settle(&mut window);
    press(&mut window, Key::Z);
    assert_eq!(circle(&window).x, 120.0);
}

#[test]
fn escape_cancels_work_and_closes_messages() {
    let folder = Folder::new("escape");
    let mut window = window(&folder);
    press(&mut window, Key::E);
    assert!(window.query_by_label("知道了").is_some(), "還沒有照片，不能輸出");
    window.key_press(Key::Escape);
    window.run_steps(3);
    assert!(window.query_by_label("知道了").is_none());

    fill(&mut window, &folder.0, 60);
    for item in &mut window.state_mut().document_mut().items {
        item.shot.whole = true;
        item.shot.found = None;
    }
    settle(&mut window);
    let before = window.state().document().to_project().shots;
    window.get_by_label("全部偵測圓鏡").click();
    window.run_steps(2);
    assert!(window.state().is_busy());
    window.key_press(Key::Escape);
    wait(&mut window, "取消", |app| !app.is_busy());
    assert!(window.state().document().to_project().shots == before, "取消就不留下半套結果");
}

#[test]
fn text_positions_can_be_typed() {
    let folder = Folder::new("texts");
    let mut window = window(&folder);
    fill(&mut window, &folder.0, 2);
    window.state_mut().document_mut().setup.texts.date.on = true;
    settle(&mut window);

    // 用快捷鍵加入標題：游標直接在文字欄位裡，打的字不會是那個快捷鍵。
    let empty = window.state().spot("新的子畫面", 0.5);
    drag(&mut window, empty, empty);
    window.key_press(Key::T);
    window.event(Event::Text("t".into()));
    window.run_steps(3);
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.event(Event::Text("第一行".into()));
    settle(&mut window);
    let titles = |window: &Window| window.state().document().setup.texts.titles.clone();
    assert_eq!(titles(&window)[0].text, "第一行");
    shot(&mut window, "texts");
    assert!(window.query_by_label_contains("有 2 段沒有相機寫入的拍攝時間").is_some());
    for (name, text) in [("X", "25"), ("顯示時間", "7.5 秒")] {
        let at = window.get_all_by_role_and_label(Role::SpinButton, name).next().unwrap().rect().center();
        window.hover_at(at);
        window.drag_at(at);
        window.drop_at(at);
        window.run_steps(3);
        window.key_press_modifiers(Modifiers::COMMAND, Key::A);
        window.event(Event::Text(text.into()));
        window.run_steps(2);
        window.key_press(Key::Enter);
        settle(&mut window);
    }
    let title = titles(&window).remove(0);
    assert_eq!((title.style.x, title.style.y, title.seconds), (0.25, 0.16, 7.5));
}
