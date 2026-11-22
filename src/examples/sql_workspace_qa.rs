//! Read-only UI QA against the local, disposable SQL Server StressTest fixture.
//! Password is read from SQLSERVER_TEST_PASSWORD and never persisted.
use app_lib::{
    assets::AppAssets,
    models::{DbEngine, RemoteConfig},
    mssql::{MsConfig, MsState, ms_connect},
    storage::create_workspace_from_config,
    ui::{MaxLearningApp, RunSql, tokio_runtime},
};
use gpui::{AppContext, Application, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;

fn main() {
    assert!(
        std::env::var_os("MAX_LEARNING_CONFIG_DIR").is_some(),
        "Set an isolated MAX_LEARNING_CONFIG_DIR for QA"
    );
    let state = MsState::default();
    let config = MsConfig {
        auth: "sql".into(),
        host: "127.0.0.1".into(),
        port: 1433,
        database: "AdventureWorksLT2019_Test".into(),
        user: "sa".into(),
        encrypt: true,
        trust_certificate: true,
        read_only: true,
    };
    let password = std::env::var("SQLSERVER_TEST_PASSWORD").expect("Set SQLSERVER_TEST_PASSWORD");
    let connected = tokio_runtime()
        .block_on(ms_connect(&state, config, password))
        .expect("Connect to disposable fixture");
    let mut ws = create_workspace_from_config(
        "SQL Server · Read-only QA".into(),
        RemoteConfig {
            engine: DbEngine::Mssql,
            host: "127.0.0.1".into(),
            port: 1433,
            database: "AdventureWorksLT2019_Test".into(),
            user: "sa".into(),
            read_only: true,
            encrypt: true,
            trust_certificate: true,
            ..RemoteConfig::default()
        },
        None,
    );
    ws.source.session_id = connected["sessionId"].as_str().map(str::to_owned);
    ws.schema = serde_json::from_value(connected["catalog"].clone()).unwrap();
    ws.sql_tabs[0].sql = "SELECT TOP (1000) * FROM StressTest.WideRows ORDER BY RowID;\nSELECT TOP (6) * FROM StressTest.BigOrders ORDER BY OrderID;\nSELECT N'Tiếng Việt 😀' AS unicode_text, CAST(9999999999999999.0001 AS decimal(20,4)) AS exact_decimal, NULL AS nullable_value;".into();
    ws.sql_tabs[0].name = "Wide rows · 121 columns".into();
    ws.sql = ws.sql_tabs[0].sql.clone();
    eprintln!("SQL_UI_QA: connected to local fixture, ready to open window");
    Application::new().with_assets(AppAssets).run(move |cx| {
        gpui_component::init(cx);
        app_lib::ui::result_table::init(cx);
        cx.bind_keys([
            gpui::KeyBinding::new("cmd-enter", RunSql, Some("SqlEditor > Input")),
            gpui::KeyBinding::new("ctrl-enter", RunSql, Some("SqlEditor > Input")),
        ]);
        cx.on_window_closed(|cx| { if cx.windows().is_empty() { cx.quit(); } }).detach();
        cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1420.0), px(900.0)), cx))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Max Learning".into()), appears_transparent: true,
                traffic_light_position: Some(gpui::point(px(14.0), px(10.0))),
            }),
            ..Default::default()
        }, |window, cx| {
            let view = cx.new(|cx| {
                let mut app = MaxLearningApp::new(window, cx);
                app.ms_state = state;
                app.active_workspace_id = Some(ws.id.clone());
                app.workspaces = vec![ws];
                app.preferences.results_height = 430.0;
                app.ensure_sql_editors_for_all_tabs(window, cx);
                app
            });
            let observed = view.downgrade();
            cx.spawn(async move |cx| {
                let mut previous = 0;
                loop {
                    gpui::Timer::after(std::time::Duration::from_secs(2)).await;
                    let snapshot = observed.read_with(cx, |app, cx| {
                        let table = app.sql_result_tables.values().flat_map(|v| v.iter()).next()?;
                        let view = table.read(cx);
                        let table = view.table.read(cx);
                        let d = table.delegate();
                        Some(serde_json::json!({
                            "cells": d.rendered_cells, "cacheMisses": d.cache_misses,
                            "cellBuildMicros": d.cell_build_micros,
                            "visibleRows": [table.visible_range().rows().start, table.visible_range().rows().end],
                            "visibleColumns": [table.visible_range().cols().start, table.visible_range().cols().end],
                        }))
                    });
                    match snapshot {
                        Ok(Some(value)) if value["cells"].as_u64().unwrap_or(0) != previous => {
                            previous = value["cells"].as_u64().unwrap_or(0);
                            eprintln!("SQL_UI_QA {value}");
                        }
                        Err(_) => break,
                        _ => {}
                    }
                }
            }).detach();
            eprintln!("SQL_UI_QA: window opened");
            cx.new(|cx| Root::new(view, window, cx))
        }).unwrap();
        cx.activate(true);
    });
}
