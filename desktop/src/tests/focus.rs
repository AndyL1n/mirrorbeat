//! 按鍵現在歸誰管：左側的清單、時間軸、輸入框，還是最上面的對話框。

use super::{drag, import, photo, press, settle, shot, title, tune, wait, window, Folder, Window};
use crate::{
    app::{App, Pick},
    model::{Cover, Item},
};
use eframe::egui::{pos2, vec2, Event, Key, Modifiers, Pos2, Role};
use egui_kittest::kittest::Queryable;

fn key(window: &mut Window, key: Key) {
    window.key_press(key);
    window.run_steps(3);
}

fn click(window: &mut Window, place: Pos2) {
    drag(window, place, place);
}

fn row(window: &Window, name: &str) -> Pos2 {
    window.get_by_role_and_label(Role::TreeItem, name).rect().center()
}

/// 清單最後一張下面的空白處。
fn blank(window: &Window) -> Pos2 {
    let below = window.get_by_label("加入照片與影片…").rect();
    pos2(below.center().x, below.top() - 24.0)
}

/// 三張照片，以及素材庫裡的兩首歌。素材庫開著。
fn stock(folder: &Folder) -> Window {
    let mut window = window(folder);
    window.state_mut().open_files((0..3).map(|index| photo(&folder.0, index)).collect());
    wait(&mut window, "照片", |app| !app.is_busy());
    let songs = [("主題曲", 880.0), ("間奏", 660.0)].map(|(name, pitch)| tune(&folder.0, name, 12, pitch));
    window.state_mut().store_music(songs.into());
    wait(&mut window, "加入多首", |app| !app.is_busy());
    settle(&mut window);
    window
}

/// 只有 doubtful 這幾張需要檢查。
fn doubt(window: &mut Window, doubtful: &[usize]) {
    for (index, item) in window.state_mut().document_mut().items.iter_mut().enumerate() {
        item.shot.found.as_mut().unwrap().confidence = if doubtful.contains(&index) { 0.2 } else { 1.0 };
    }
    settle(window);
}

fn search(window: &mut Window, text: &str) {
    window.get_all_by_role(Role::TextInput).next().unwrap().focus();
    window.run_steps(2);
    window.event(Event::Text(text.into()));
    window.run_steps(2);
    key(window, Key::Escape);
}

#[test]
fn music_dropped_on_the_timeline_takes_the_keys_along() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("focus_drop");
    let mut window = stock(&folder);
    shot(&mut window, "focus-1-library");
    let (from, to) = (row(&window, "主題曲"), window.state().spot("新的音樂", 0.0) + vec2(3.0, 0.0));
    drag(&mut window, from, to);
    wait(&mut window, "可以播放", App::is_playable);
    assert!(matches!(window.state().picked(), Some(Pick::Sound(_))));
    shot(&mut window, "focus-2-timeline");

    key(&mut window, Key::Space);
    assert!(window.state().is_playing() && !window.state().is_auditioning(), "空白鍵播放的是作品");
    key(&mut window, Key::Space);
    key(&mut window, Key::Delete);
    assert!(window.query_by_label("刪除音樂").is_none(), "剛放上時間軸，不能變成刪除素材庫的檔案");
    assert!(window.state().document().songs.is_empty());
    assert_eq!(window.state().library().tracks().len(), 2);
}

#[test]
fn keys_for_the_library_never_reach_the_project() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("focus_library");
    let mut window = stock(&folder);
    let titles = |window: &Window| -> Vec<String> {
        window.state().library().tracks().iter().map(|track| track.title.clone()).collect()
    };
    let chosen = |window: &Window| {
        let id = window.state().chosen_music().unwrap().0;
        window.state().library().track(&id).unwrap().title
    };

    // Home 與 End 在清單裡移動。
    let first = window.get_all_by_role(Role::TreeItem).next().unwrap().rect().center();
    click(&mut window, first);
    let top = chosen(&window);
    key(&mut window, Key::End);
    assert_ne!(chosen(&window), top);
    key(&mut window, Key::Home);
    assert_eq!((chosen(&window), window.state().position()), (top, 0.0));

    // 選取的歌被搜尋濾掉了：這些鍵不能改到素材庫裡看不見的歌，也不能漏給專案。
    click(&mut window, first);
    search(&mut window, "沒有這首歌");
    let before = (window.state().chosen(), window.state().chosen_music(), titles(&window));
    press(&mut window, Key::A);
    for pressed in [Key::End, Key::ArrowRight, Key::ArrowLeft, Key::Delete, Key::F2, Key::Enter] {
        key(&mut window, pressed);
        assert_eq!(window.state().position(), 0.0, "{pressed:?} 移動了播放頭");
    }
    assert_eq!((window.state().chosen(), window.state().chosen_music(), titles(&window)), before);
    assert_eq!(window.state().document().items.len(), 3);
}

#[test]
fn a_new_name_is_kept_when_its_row_disappears() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("focus_rename");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    press(&mut window, Key::M);
    wait(&mut window, "清單", App::is_listed);
    let place = row(&window, "片段 1");
    click(&mut window, place);
    key(&mut window, Key::F2);
    window.event(Event::Text("副歌".into()));
    window.run_steps(2);
    // 搜尋的字直接換掉，正在改名的那一列跟著不見。
    window.state_mut().search_music("沒有這個片段");
    window.run_steps(3);
    wait(&mut window, "改名", |app| !app.is_busy());
    assert_eq!(window.state().library().tracks()[0].clips[0].name, "副歌");
    window.state_mut().search_music("");
    window.run_steps(3);
    assert!(window.query_by_role_and_label(Role::TreeItem, "副歌").is_some());
    let fields = window.get_all_by_role(Role::TextInput).count();
    assert_eq!(fields, 1, "只剩搜尋欄，沒有卡住的輸入框");
}

#[test]
fn a_collapsed_list_does_not_take_keys() {
    let folder = Folder::new("focus_collapsed");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    settle(&mut window);
    let first = window.get_by_label("1. 照片 0.png").rect().center();
    click(&mut window, first);
    press(&mut window, Key::B);
    settle(&mut window);
    let last = window.state().document().plan().total();
    key(&mut window, Key::End);
    assert!(window.state().position() > last - 0.1, "收起來的清單不能收走 End：{}", window.state().position());
    key(&mut window, Key::Home);
    assert_eq!(window.state().position(), 0.0);

    // 清單原本的位置現在是別的東西，點在那裡也一樣。
    click(&mut window, pos2(first.x.min(20.0), first.y));
    key(&mut window, Key::End);
    assert!(window.state().position() > last - 0.1, "{}", window.state().position());
}

#[test]
fn sideways_arrows_move_the_playhead_in_a_plain_list() {
    let folder = Folder::new("focus_arrows");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    settle(&mut window);
    let first = window.get_by_label("1. 照片 0.png").rect().center();
    click(&mut window, first);
    key(&mut window, Key::ArrowRight);
    let after = window.state().position();
    assert!(after > 0.0 && after < 0.1 && window.state().chosen() == (0, vec![0]), "{after}");
    key(&mut window, Key::ArrowLeft);
    assert_eq!(window.state().position(), 0.0);
    key(&mut window, Key::ArrowDown);
    assert_eq!(window.state().chosen(), (1, vec![1]), "上下仍然是換一張");
}

#[test]
fn delete_follows_the_last_click() {
    let folder = Folder::new("focus_delete");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    press(&mut window, Key::Num2);
    window.state_mut().document_mut().titles_mut().push(title("片名"));
    settle(&mut window);
    let place = window.state().spot("文字", 0.5);
    let counts = |window: &Window| {
        let document = window.state().document();
        (document.items.len(), document.setup.texts.titles.len(), document.songs.len())
    };

    // 點過清單的空白處，刪除鍵就不再對著時間軸上的標題。
    click(&mut window, place);
    assert_eq!(window.state().picked(), Some(Pick::Title(0)));
    let empty = blank(&window);
    click(&mut window, empty);
    assert_eq!(window.state().picked(), None);
    key(&mut window, Key::Delete);
    assert_eq!(counts(&window), (3, 1, 1));

    // 用快捷鍵加了標題之後，刪除鍵對著新的標題。
    click(&mut window, empty);
    key(&mut window, Key::T);
    key(&mut window, Key::Escape);
    assert_eq!(counts(&window), (3, 2, 1));
    key(&mut window, Key::Delete);
    assert_eq!(counts(&window), (3, 1, 1));

    // 用快捷鍵切回照片分頁，刪除鍵也跟著給照片。
    click(&mut window, place);
    press(&mut window, Key::M);
    press(&mut window, Key::M);
    settle(&mut window);
    key(&mut window, Key::Delete);
    assert_eq!(counts(&window), (2, 1, 1));
}

#[test]
fn review_keys_wait_until_typing_is_done() {
    let folder = Folder::new("focus_typing");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    doubt(&mut window, &[1, 2]);
    let sure = |window: &Window| window.state().document().items.iter().filter(|item| item.is_sure()).count();
    let second = window.get_by_label("2. 照片 1.png").rect().center();
    click(&mut window, second);
    key(&mut window, Key::T);
    key(&mut window, Key::F4);
    key(&mut window, Key::F3);
    assert_eq!((sure(&window), window.state().chosen().0), (2, 1), "正在打標題");
    assert_eq!(window.state().picked(), Some(Pick::Title(0)));
    key(&mut window, Key::Escape);
    key(&mut window, Key::F4);
    assert_eq!((sure(&window), window.state().chosen().0), (3, 2));
}

#[test]
fn undo_in_the_search_box_leaves_the_project_alone() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("focus_undo");
    let mut window = stock(&folder);
    window.state_mut().document_mut().setup.crf = 25;
    settle(&mut window);
    window.get_all_by_role(Role::TextInput).next().unwrap().focus();
    window.run_steps(2);
    window.event(Event::Text("主題".into()));
    settle(&mut window);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().setup.crf, 25, "搜尋的字不是專案的內容");
    key(&mut window, Key::Escape);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().setup.crf, 18);

    // 改名的欄位也一樣。
    press(&mut window, Key::Y);
    window.state_mut().search_music("");
    window.run_steps(2);
    let place = row(&window, "主題曲");
    click(&mut window, place);
    key(&mut window, Key::F2);
    press(&mut window, Key::Z);
    assert_eq!(window.state().document().setup.crf, 25);
}

#[test]
fn every_key_press_is_one_step() {
    let folder = Folder::new("focus_steps");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    doubt(&mut window, &[2, 3]);
    let count = |window: &Window| window.state().document().items.len();
    let quick = |window: &mut Window, key| {
        window.key_press(key);
        window.step();
    };

    // 分割完馬上刪除是兩步，而且不用等就看得到這一步的名稱。
    let place = window.state().spot("主畫面", 0.8);
    click(&mut window, place);
    quick(&mut window, Key::S);
    assert_eq!((count(&window), window.state().undo_name()), (5, Some("分割片段")));
    quick(&mut window, Key::Delete);
    assert_eq!((count(&window), window.state().undo_name()), (4, Some("移除片段")));
    press(&mut window, Key::Z);
    assert_eq!((count(&window), window.state().undo_name()), (5, Some("分割片段")));
    press(&mut window, Key::Z);
    assert_eq!(count(&window), 4);

    // F4 連按兩下也是兩步。
    let sure = |window: &Window| window.state().document().items.iter().filter(|item| item.is_sure()).count();
    let third = window.get_by_label("3. 照片 2.png").rect().center();
    click(&mut window, third);
    quick(&mut window, Key::F4);
    quick(&mut window, Key::F4);
    assert_eq!(sure(&window), 4);
    press(&mut window, Key::Z);
    assert_eq!(sure(&window), 3);

    // 加入標題和接著打的字分開。
    quick(&mut window, Key::T);
    assert_eq!(window.state().undo_name(), Some("加入標題"));
    window.step();
    window.event(Event::Text("片名".into()));
    settle(&mut window);
    assert_eq!(window.state().undo_name(), Some("文字"));
    let titles = |window: &Window| window.state().document().setup.texts.titles.len();
    press(&mut window, Key::Z);
    assert_eq!(titles(&window), 1);
    press(&mut window, Key::Z);
    assert_eq!(titles(&window), 0);

    // 還沒算完成一步的時候，名稱就是現在按復原會退回的那件事。
    window.state_mut().document_mut().setup.crf = 25;
    window.run_steps(1);
    assert_eq!(window.state().undo_name(), Some("輸出設定"));
}

#[test]
fn splits_are_named_after_their_track() {
    let folder = Folder::new("focus_names");
    let mut window = window(&folder);
    import(&mut window, &folder.0);
    let document = window.state_mut().document_mut();
    let mut long = title("片名");
    long.seconds = 5.0;
    document.titles_mut().push(long);
    settle(&mut window);
    let (from, to) = (window.state().spot("主畫面", 0.5), window.state().spot("新的子畫面", 1.0));
    drag(&mut window, from, to);
    let layer = window.state().document().covers[0].layer.clone();
    let inside = layer.at + layer.length / 2.0;
    for (lane, time, name) in [("文字", 2.0, "分割標題"), ("音樂", 3.0, "分割音樂"), ("子畫面", inside, "分割子畫面")] {
        let (empty, place) = (window.state().spot("新的音樂", time), window.state().spot(lane, time));
        click(&mut window, empty);
        click(&mut window, place);
        key(&mut window, Key::S);
        assert_eq!(window.state().undo_name(), Some(name));
    }
    window.state_mut().document_mut().titles_mut().push(title("片名"));
    window.run_steps(1);
    assert_eq!(window.state().undo_name(), Some("加入標題"), "一樣的字不一定是分割出來的");

    // 主畫面留著同一張照片時，把子畫面放回去也不是分割。
    let document = window.state_mut().document_mut();
    let (item, layer) = (document.items[0].clone(), document.covers[0].layer.clone());
    document.covers.push(Cover::new(item.media.clone(), layer));
    settle(&mut window);
    let document = window.state_mut().document_mut();
    document.covers.pop();
    document.items.insert(1, Item::new(item.media, item.shot));
    window.run_steps(1);
    assert_eq!(window.state().undo_name(), Some("移到主畫面"));
}

#[test]
fn only_the_top_dialog_gets_the_keys() {
    let folder = Folder::new("focus_dialogs");
    let mut window = window(&folder);
    window.state_mut().open_files(vec![photo(&folder.0, 0)]);
    wait(&mut window, "照片", |app| !app.is_busy());
    settle(&mut window);
    let asks = |window: &Window| window.query_by_label("還原上次的內容").is_some();
    press(&mut window, Key::N);
    assert!(window.state().is_asking());
    for pressed in [Key::Enter, Key::Escape] {
        window.state_mut().tell("上面的訊息");
        window.run_steps(3);
        key(&mut window, pressed);
        assert!(window.query_by_label("上面的訊息").is_none() && window.state().is_asking(), "{pressed:?}");
    }
    key(&mut window, Key::Escape);
    assert!(!window.state().is_asking() && window.state().document().items.len() == 1);

    // 沒有正常關閉，下次開啟會問要不要還原。
    drop(window);
    let mut window = self::window(&folder);
    settle(&mut window);
    assert!(asks(&window));
    for pressed in [Key::Enter, Key::Escape] {
        window.state_mut().tell("上面的訊息");
        window.run_steps(3);
        key(&mut window, pressed);
        assert!(window.query_by_label("上面的訊息").is_none() && asks(&window), "{pressed:?}");
    }
    key(&mut window, Key::Enter);
    wait(&mut window, "還原", |app| !app.is_busy() && app.document().items.len() == 1);
}

#[test]
fn keys_in_the_trim_window_respect_its_fields() {
    if mirrorbeat::ffmpeg::find().is_none() {
        eprintln!("略過：找不到 FFmpeg");
        return;
    }
    let folder = Folder::new("focus_trim");
    let mut window = window(&folder);
    let open = |window: &mut Window| {
        window.state_mut().open_files(vec![tune(&folder.0, "主題曲", 12, 880.0)]);
        wait(window, "波形", App::is_trimming);
        settle(window);
    };
    open(&mut window);
    // 在起點輸入數字後按 Enter 是確認數字，不是採用這段。
    window.get_by_role_and_label(Role::SpinButton, "起點").click();
    window.run_steps(3);
    window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.event(Event::Text("2".into()));
    window.run_steps(2);
    key(&mut window, Key::Enter);
    assert!(window.state().is_trimming(), "數字欄的 Enter 關掉了視窗");
    assert_eq!(window.state().trim().range, (2.0, 12.0));

    // 不在欄位裡的時候，Enter 就是按下「加到時間軸」。
    key(&mut window, Key::Enter);
    wait(&mut window, "拍點", |app| !app.is_busy());
    assert!(!window.state().is_trimming() && window.state().document().songs[0].sound.range == (2.0, 12.0));

    // 名稱打到一半，按一次 Esc 就取消。
    open(&mut window);
    window.get_by_role_and_label(Role::TextInput, "片段名稱").focus();
    window.run_steps(2);
    window.event(Event::Text("副歌".into()));
    window.run_steps(2);
    key(&mut window, Key::Escape);
    assert!(!window.state().is_trimming());
}
