#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod frames;
mod model;
mod player;
#[allow(dead_code)] // 時間軸接上影片之前還沒有人用。
mod reels;
mod selftest;
mod settings;
mod startup;
mod tasks;
#[cfg(test)]
mod tests;
mod trim;

use eframe::egui;
use std::{path::PathBuf, process::ExitCode, sync::Arc};

/// 介面用系統的中文與符號字型；程式不附字型檔。
fn use_system_font(context: &egui::Context) {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let folder = PathBuf::from(root).join("Fonts");
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |place: usize, names: &[&str]| {
        if let Some(font) = names.iter().find_map(|name| std::fs::read(folder.join(name)).ok()) {
            fonts.font_data.insert(names[0].into(), Arc::new(egui::FontData::from_owned(font)));
            for family in fonts.families.values_mut() {
                family.insert(place.min(family.len()), names[0].into());
            }
        }
    };
    add(0, &["msjh.ttc", "msyh.ttc", "YuGothM.ttc", "malgun.ttf"]);
    add(1, &["seguisym.ttf"]);
    context.set_fonts(fonts);
}

/// 視窗打不開時沒有別的地方可以說明，用系統的訊息框。
fn explain(error: &eframe::Error) {
    let text = format!("無法開啟視窗：{error}\n\n請更新顯示卡驅動程式後再試一次。");
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("MirrorBeat").set_description(text).show();
}

fn main() -> ExitCode {
    let files = startup::files();
    let icon = image::load_from_memory(include_bytes!("../../assets/icon.png")).ok().map(|icon| {
        let icon = icon.into_rgba8();
        egui::IconData {
            width: icon.width(),
            height: icon.height(),
            rgba: icon.into_raw(),
        }
    });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(app::NAME)
        .with_inner_size([1280.0, 860.0])
        .with_min_inner_size([860.0, 560.0]);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let result = eframe::run_native(
        "MirrorBeat",
        options,
        Box::new(move |creation| {
            use_system_font(&creation.egui_ctx);
            Ok(Box::new(app::App::new(&creation.egui_ctx, settings::Settings::load(), files)))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            explain(&error);
            ExitCode::FAILURE
        }
    }
}
