mod appearance;
pub mod assets;
pub mod database;
mod sql;
// Preserve the public driver path for existing consumers.
pub use database::mssql;
pub mod models;
pub mod storage;
pub mod ui;

use assets::AppAssets;
use gpui::{
    AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};
use gpui_component::Root;
use ui::MaxLearningApp;

gpui::actions!(desktop, [Quit]);

pub fn run() {
    // Initialize the multi-thread Tokio runtime for sqlx (PostgreSQL) & tiberius (SQL Server)
    let _ = ui::tokio_runtime();

    let app = Application::new().with_assets(AppAssets);

    app.run(move |cx| {
        ui::theme::register_fonts(cx);
        gpui_component::init(cx);
        ui::result_table::init(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![gpui::Menu {
            name: "Max Learning".into(),
            items: vec![gpui::MenuItem::action("Quit Max Learning", Quit)],
        }]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.bind_keys([
            gpui::KeyBinding::new("cmd-enter", ui::RunSql, Some("SqlEditor > Input")),
            gpui::KeyBinding::new("ctrl-enter", ui::RunSql, Some("SqlEditor > Input")),
            gpui::KeyBinding::new("f5", ui::RunSql, Some("SqlEditor > Input")),
        ]);

        let bounds = Bounds::centered(None, size(px(1420.0), px(900.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Maximized(bounds)),
            window_min_size: Some(size(px(1040.0), px(680.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Max Learning".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(10.0))),
            }),
            ..Default::default()
        };

        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| MaxLearningApp::new(window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("Failed to open GPUI window");

        cx.activate(true);
    });
}

#[cfg(test)]
#[path = "../vendor/gpui-component/src/input/multi_cursor.rs"]
mod multi_cursor_regressions;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../vendor/gpui-component/src/history.rs"]
mod input_history_regressions;
