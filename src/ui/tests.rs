use super::*;

fn test_workspace() -> WorkspaceDefinition {
    let config = serde_json::from_value(serde_json::json!({
        "engine": "mssql", "host": "localhost", "port": 1433, "database": "master", "user": "sa"
    }))
    .unwrap();
    create_workspace_from_config("Test".into(), config, None)
}

#[test]
fn reconnect_reuses_workspace_and_preserves_sql_tabs_and_database_selections() {
    let mut owner = test_workspace();
    owner.sql_tabs[0].sql = "SELECT N'Việt 😀';\nSELECT 2;".into();
    owner.sql_tabs[0].query_database = Some("analytics".into());
    let tabs = owner.sql_tabs.clone();
    let layout = owner.sql_layout.clone();
    let mut source = owner.source.clone();
    source.session_id = Some("reconnected-session".into());
    source
        .database_sessions
        .insert(source.config.database.clone(), "reconnected-session".into());
    owner.source.session_id = None;
    owner.source.database_sessions.clear();
    let workspaces = vec![owner.clone()];
    assert_eq!(workspaces.iter().filter(|ws| ws.is_connected()).count(), 0);
    assert_eq!(
        MaxLearningApp::connection_workspace_id(&workspaces, None, &source.config),
        Some(owner.id.clone())
    );
    MaxLearningApp::replace_workspace_connection(&mut owner, source, DatabaseSchema::default());
    assert!(owner.is_connected());
    assert_eq!(owner.sql_tabs, tabs);
    assert_eq!(owner.sql_layout, layout);
    let workspaces = vec![owner.clone()];
    assert_eq!(
        workspaces
            .iter()
            .filter(|ws| ws.is_connected())
            .map(|ws| &ws.id)
            .collect::<Vec<_>>(),
        [&owner.id]
    );
    let group = owner.sql_layout.as_ref().unwrap().groups[0].id.clone();
    assert_eq!(
        MaxLearningApp::new_sql_tab_target(&workspaces, &owner, &group),
        (None, "analytics".into())
    );
}

#[test]
fn new_tab_inherits_the_target_panes_server_and_database_even_after_disconnect() {
    let mut owner = test_workspace();
    let mut other = test_workspace();
    other.source.config.database = "production".into();
    owner.sql_tabs[0].connection_id = Some(other.id.clone());
    owner.sql_tabs[0].query_database = Some("reporting".into());
    let second = SqlTab {
        id: "second-tab".into(),
        connection_id: None,
        query_database: Some("local-db".into()),
        ..owner.sql_tabs[0].clone()
    };
    owner.sql_tabs.push(second);
    owner
        .sql_layout
        .as_mut()
        .unwrap()
        .groups
        .push(SqlPaneGroup {
            id: "second-pane".into(),
            tab_ids: vec!["second-tab".into()],
            active_tab_id: "second-tab".into(),
            results: None,
        });
    owner.active_sql_tab_id = Some("second-tab".into());
    let group = owner.sql_layout.as_ref().unwrap().groups[0].id.clone();
    let workspaces = vec![owner.clone(), other.clone()];
    assert_eq!(
        MaxLearningApp::new_sql_tab_target(&workspaces, &owner, &group),
        (Some(other.id.clone()), "reporting".into())
    );
    assert_eq!(
        MaxLearningApp::new_sql_tab_target(&workspaces, &owner, "second-pane"),
        (None, "local-db".into())
    );
    owner.sql_tabs[0].query_database = None;
    let workspaces = vec![owner.clone(), other.clone()];
    assert_eq!(
        MaxLearningApp::new_sql_tab_target(&workspaces, &owner, &group),
        (Some(other.id.clone()), "production".into())
    );
    let mut changed_config = other.source.config.clone();
    changed_config.host = "another-server".into();
    assert!(MaxLearningApp::connection_workspace_id(&workspaces, None, &changed_config).is_none());
    assert_eq!(
        MaxLearningApp::connection_workspace_id(&workspaces, Some(&other.id), &changed_config),
        Some(other.id)
    );
}

#[test]
fn creating_a_tab_after_deleting_the_last_file_restores_a_valid_pane() {
    let mut workspace = test_workspace();
    let mut tab = workspace.sql_tabs.pop().unwrap();
    workspace.active_sql_tab_id = None;
    workspace.sql_layout.as_mut().unwrap().groups.clear();
    tab.id = "new-tab".into();
    MaxLearningApp::insert_sql_tab(&mut workspace, "pane-default", tab);
    let layout = workspace.sql_layout.as_ref().unwrap();
    assert_eq!(layout.active_group_id, "pane-default");
    assert_eq!(layout.groups[0].tab_ids, ["new-tab"]);
    assert_eq!(layout.groups[0].active_tab_id, "new-tab");
    assert_eq!(workspace.active_sql_tab_id.as_deref(), Some("new-tab"));
}

#[test]
fn deleting_folder_closes_bound_tabs_and_repairs_panes_even_for_last_or_protected_tabs() {
    let mut workspace = test_workspace();
    let tab = workspace.sql_tabs[0].clone();
    workspace.sql_tabs[0].file_path = Some("/queries/reports/a.sql".into());
    workspace.sql_tabs[0].locked = true;
    workspace.sql_tabs[0].pinned = true;
    workspace.sql_tabs.push(SqlTab {
        id: "nested".into(),
        file_path: Some("/queries/reports/nested/b.sql".into()),
        ..tab.clone()
    });
    workspace.sql_tabs.push(SqlTab {
        id: "keep".into(),
        file_path: Some("/queries/reports-old/a.sql".into()),
        ..tab
    });
    workspace
        .sql_layout
        .as_mut()
        .unwrap()
        .groups
        .push(SqlPaneGroup {
            id: "second".into(),
            tab_ids: vec!["nested".into(), "keep".into()],
            active_tab_id: "nested".into(),
            results: None,
        });
    let removed = MaxLearningApp::remove_deleted_file_tabs(
        &mut workspace,
        std::path::Path::new("/queries/reports"),
    );
    assert_eq!(removed.len(), 2);
    assert_eq!(workspace.sql_tabs.len(), 1);
    assert_eq!(workspace.active_sql_tab_id.as_deref(), Some("keep"));
    let layout = workspace.sql_layout.as_ref().unwrap();
    assert_eq!(layout.groups.len(), 1);
    assert_eq!(layout.groups[0].active_tab_id, "keep");
    assert_eq!(layout.active_group_id, "second");
    assert!(
        MaxLearningApp::remove_deleted_file_tabs(
            &mut workspace,
            std::path::Path::new("/queries/missing.sql")
        )
        .is_empty()
    );
    assert_eq!(
        MaxLearningApp::remove_deleted_file_tabs(
            &mut workspace,
            std::path::Path::new("/queries/reports-old/a.sql")
        ),
        ["keep"]
    );
    assert!(workspace.sql_tabs.is_empty());
    assert!(workspace.active_sql_tab_id.is_none());
    assert!(workspace.sql_layout.as_ref().unwrap().groups.is_empty());
}

#[test]
fn reopened_tab_keeps_its_sql_and_database_and_restores_its_position() {
    let mut workspace = test_workspace();
    let mut tab = workspace.sql_tabs[0].clone();
    tab.id = "report-tab".into();
    tab.sql = "SELECT N'Đã sửa';".into();
    tab.connection_id = Some("reporting-server".into());
    tab.query_database = Some("reporting".into());
    tab.file_path = Some("/queries/report.sql".into());
    let group = &mut workspace.sql_layout.as_mut().unwrap().groups[0];
    let group_id = group.id.clone();
    group.tab_ids.insert(0, tab.id.clone());
    workspace.sql_tabs.push(tab.clone());

    let (removed, position) =
        MaxLearningApp::remove_sql_tab(&mut workspace, &group_id, &tab.id, false).unwrap();
    ClosedSqlTab {
        workspace_id: workspace.id.clone(),
        group_id,
        position,
        tab: removed,
    }
    .restore(&mut workspace);

    assert_eq!(workspace.sql_tabs.last(), Some(&tab));
    assert_eq!(
        workspace.active_sql_tab_id.as_deref(),
        Some(tab.id.as_str())
    );
    assert_eq!(workspace.sql_layout.unwrap().groups[0].tab_ids[0], tab.id);
}

#[test]
fn closing_a_panes_tabs_preserves_protected_tabs_and_the_last_tab_of_a_running_pane() {
    let mut workspace = test_workspace();
    let tab = workspace.sql_tabs[0].clone();
    let keep_id = tab.id.clone();
    let layout = workspace.sql_layout.as_mut().unwrap();
    let first_pane = layout.active_group_id.clone();

    for (id, pinned, locked) in [
        ("pinned", true, false),
        ("locked", false, true),
        ("plain", false, false),
    ] {
        workspace.sql_tabs.push(SqlTab {
            id: id.into(),
            pinned,
            locked,
            ..tab.clone()
        });
    }
    layout.groups.push(SqlPaneGroup {
        id: "second".into(),
        tab_ids: vec!["pinned".into(), "locked".into(), "plain".into()],
        active_tab_id: "plain".into(),
        results: Default::default(),
    });

    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "pinned", false).is_none());
    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "locked", false).is_none());
    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "plain", false).is_some());

    workspace
        .sql_tabs
        .iter_mut()
        .find(|tab| tab.id == "pinned")
        .unwrap()
        .pinned = false;
    workspace
        .sql_tabs
        .iter_mut()
        .find(|tab| tab.id == "locked")
        .unwrap()
        .locked = false;
    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "pinned", true).is_some());
    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "locked", true).is_none());
    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, "second", "locked", false).is_some());
    assert_eq!(workspace.sql_layout.as_ref().unwrap().groups.len(), 1);
    assert!(MaxLearningApp::remove_sql_tab(&mut workspace, &first_pane, &keep_id, false).is_none());
}
