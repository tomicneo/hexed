#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! hexed: a hex editor, disassembler, decompiler and debugger for reverse engineering.
use eframe::egui::ViewportBuilder;
use hexed::{
    presence::Presence,
    re::decompile,
    ui::{App, chrome, source},
};

fn main() -> eframe::Result {
    if std::env::args_os().nth(1).is_some_and(|a| a == decompile::HELPER) {
        decompile::serve();
    }
    let words: Vec<_> = std::env::args_os().skip(1).collect();
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("hexed")
            .with_app_id("hexed")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([760.0, 480.0])
            .with_decorations(!chrome::CUSTOM_FRAME)
            .with_icon(chrome::window_icon()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "hexed",
        options,
        Box::new(move |cc| {
            let mut app = App::new(cc);
            app.presence = Presence::discord();
            source::begin(&mut app, &cc.egui_ctx, &words, &std::env::current_dir().unwrap_or_default());
            Ok(Box::new(app))
        }),
    )
}
