use super::*;

#[test]
fn project_template_is_published_as_a_valid_canonical_project() {
    let parent = tempfile::tempdir().expect("parent");
    let result = create_project(&ProjectTemplateRequest {
        parent_dir: parent.path().to_string_lossy().into_owned(),
        folder_name: "daily-cad".to_owned(),
        project_name: "Daily CAD".to_owned(),
        drawing: "plan".to_owned(),
        paper: "A3".to_owned(),
        orientation: cad_model::SheetOrientation::Landscape,
        scale_denominator: 100,
    })
    .expect("create project");

    let project = cad_model::load_project(&result.project_path).expect("load project");
    assert_eq!(project.project.name, "Daily CAD");
    assert_eq!(project.drawings.len(), 1);
    let plan = project
        .drawings
        .iter()
        .find(|drawing| drawing.name == "plan")
        .expect("plan");
    assert_eq!(plan.layouts.layouts["default"].scale, "1/100");
    assert!(
        cad_check::check_loaded_project(&project)
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error)
    );
}

#[test]
fn drawing_templates_add_and_duplicate_without_reusing_entity_ids() {
    let parent = tempfile::tempdir().expect("parent");
    let created = create_project(&ProjectTemplateRequest {
        parent_dir: parent.path().to_string_lossy().into_owned(),
        folder_name: "drawing-ops".to_owned(),
        project_name: "Drawing operations".to_owned(),
        drawing: "plan".to_owned(),
        paper: "A3".to_owned(),
        orientation: cad_model::SheetOrientation::Landscape,
        scale_denominator: 100,
    })
    .expect("create project");
    let source = Path::new(&created.project_path).join("drawings/plan/entities.ndjson");
    fs::write(
        &source,
        "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000000\",\"type\":\"line\",\"layer\":\"0-1\",\"p1\":[0.0,0.0],\"p2\":[10.0,0.0]}\n",
    )
    .expect("source entity");
    let line = fs::read_to_string(&source).expect("line");
    let dimension = serde_json::json!({
        "schema_version": cad_model::CURRENT_SCHEMA_VERSION,
        "id": "ent_01JZ0000000000000000000001",
        "type": "dimension", "layer": "0-1", "style": "standard",
        "p1": [0, 0], "p2": [10, 0], "offset": 2,
        "measurement": {
            "kind": "aligned",
            "first": {"kind": "entity", "entity_id": "ent_01JZ0000000000000000000000", "feature": "start"},
            "second": {"kind": "entity", "entity_id": "ent_01JZ0000000000000000000000", "feature": "end"}
        }
    });
    // Put the dimension before its target to exercise forward references.
    fs::write(&source, format!("{dimension}\n{line}")).expect("associated dimension");

    add_drawing(&DrawingTemplateRequest {
        project_path: created.project_path.clone(),
        drawing: "detail".to_owned(),
        paper: "A4".to_owned(),
        orientation: cad_model::SheetOrientation::Portrait,
        scale_denominator: 20,
    })
    .expect("add drawing");
    duplicate_drawing(&DuplicateDrawingRequest {
        project_path: created.project_path.clone(),
        source_drawing: "plan".to_owned(),
        drawing: "plan-copy".to_owned(),
    })
    .expect("duplicate drawing");

    let project = cad_model::load_project(&created.project_path).expect("load project");
    assert_eq!(project.drawings.len(), 3);
    let original_id = project
        .drawings
        .iter()
        .find(|drawing| drawing.name == "plan")
        .expect("plan")
        .entities[0]
        .entity
        .id()
        .as_str()
        .to_owned();
    let copied_id = project
        .drawings
        .iter()
        .find(|drawing| drawing.name == "plan-copy")
        .expect("plan copy")
        .entities[0]
        .entity
        .id()
        .as_str()
        .to_owned();
    assert_ne!(original_id, copied_id);
    let copy = project
        .drawings
        .iter()
        .find(|drawing| drawing.name == "plan-copy")
        .unwrap();
    assert_eq!(
        cad_model::evaluate_dimension(&project, &copy.entities[0].entity)
            .unwrap()
            .measured,
        10.0
    );
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        format!("{dimension}\n{line}")
    );
    assert!(
        cad_check::check_loaded_project(&project)
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error)
    );

    let root = Path::new(&created.project_path);
    let before = cad_model::source_manifest(root).unwrap();
    let layouts = fs::read(root.join("drawings/plan/layouts.toml")).unwrap();
    // Without its target line this dimension must never reach the drawings directory.
    assert!(matches!(
        publish_drawing_bytes(
            root,
            "invalid-copy",
            &layouts,
            format!("{dimension}\n").as_bytes()
        ),
        Err(EditError::CheckFailed(_))
    ));
    assert!(!root.join("drawings/invalid-copy").exists());
    assert_eq!(cad_model::source_manifest(root).unwrap(), before);
}

#[test]
fn project_template_refuses_unsafe_or_existing_destinations() {
    let parent = tempfile::tempdir().expect("parent");
    let mut request = ProjectTemplateRequest {
        parent_dir: parent.path().to_string_lossy().into_owned(),
        folder_name: "../escape".to_owned(),
        project_name: "Unsafe".to_owned(),
        drawing: "plan".to_owned(),
        paper: "A3".to_owned(),
        orientation: cad_model::SheetOrientation::Landscape,
        scale_denominator: 100,
    };
    assert!(matches!(
        create_project(&request),
        Err(EditError::InvalidEntity(_))
    ));
    request.folder_name = "safe".to_owned();
    create_project(&request).expect("first create");
    assert!(matches!(
        create_project(&request),
        Err(EditError::RevisionConflict)
    ));
}

#[test]
fn source_transaction_rejects_jww_interop_files() {
    let error = validate_source_relative_path(Path::new("interop/jww/original.jww"))
        .expect_err("JWW provenance is not editable source");
    assert!(matches!(error, EditError::InvalidEntity(_)));
}

#[test]
fn source_transaction_publishes_and_cleans_its_journal() {
    let temp = test_project(false);
    let relative = Path::new("drawings/plan/entities.ndjson");
    let path = temp.path().join(relative);
    let original = fs::read(&path).expect("original");
    let permissions = capture_permissions(&fs::metadata(&path).expect("metadata").permissions());
    SourceTransaction::new(temp.path(), "test.replace")
        .expect("transaction")
        .replace(
            relative,
            b"replacement\n",
            &revision(&original),
            &permissions,
        )
        .expect("replace");

    assert_eq!(fs::read(&path).expect("replacement"), b"replacement\n");
    assert_eq!(
        fs::read_dir(temp.path().join("build/.cad-transactions"))
            .expect("transaction directory")
            .count(),
        0
    );
}

#[cfg(unix)]
#[test]
fn source_transaction_rejects_a_symlinked_source_file() {
    use std::os::unix::fs::symlink;

    let temp = test_project(false);
    let relative = Path::new("drawings/plan/entities.ndjson");
    let path = temp.path().join(relative);
    let external = tempfile::NamedTempFile::new().expect("external");
    fs::write(external.path(), b"external\n").expect("external bytes");
    fs::remove_file(&path).expect("remove source fixture");
    symlink(external.path(), &path).expect("source symlink");
    let permissions = capture_permissions(
        &fs::metadata(external.path())
            .expect("external metadata")
            .permissions(),
    );

    let result = SourceTransaction::new(temp.path(), "test.replace")
        .expect("transaction")
        .replace(
            relative,
            b"replacement\n",
            &revision(b"external\n"),
            &permissions,
        );
    assert!(matches!(result, Err(EditError::InvalidEntity(_))));
    assert_eq!(fs::read(external.path()).expect("external"), b"external\n");
}

#[test]
fn ambiguous_crash_recovery_preserves_every_observed_version() {
    let temp = test_project(false);
    let target = entities_path(temp.path(), "plan");
    let original = fs::read(&target).expect("original");
    let staging =
        tempfile::NamedTempFile::new_in(target.parent().expect("parent")).expect("staging");
    fs::write(staging.path(), &original).expect("staging bytes");
    let transaction = prepare_source_journal(
        temp.path(),
        &target,
        staging.path(),
        b"desired\n",
        &revision(&original),
        "test.recovery",
    )
    .expect("journal");
    fs::write(&target, b"external\n").expect("external edit");

    let error = recover_source_transactions(temp.path()).expect_err("recovery conflict");
    let EditError::RecoveryRequired { recovery_path } = error else {
        panic!("expected recovery-required error");
    };
    assert_eq!(fs::read(&target).expect("target"), b"external\n");
    assert_eq!(
        fs::read(recovery_path.join("desired.bin")).expect("desired recovery"),
        b"desired\n"
    );
    assert_eq!(
        fs::read(recovery_path.join("target.bin")).expect("target recovery"),
        b"external\n"
    );
    assert!(recovery_path.join("manifest.json").is_file());
    assert!(!transaction.exists());
}

#[test]
fn completed_exchange_recovery_is_idempotent() {
    let temp = test_project(false);
    let target = entities_path(temp.path(), "plan");
    let original = fs::read(&target).expect("original");
    let staging =
        tempfile::NamedTempFile::new_in(target.parent().expect("parent")).expect("staging");
    fs::write(staging.path(), b"desired\n").expect("staging bytes");
    prepare_source_journal(
        temp.path(),
        &target,
        staging.path(),
        b"desired\n",
        &revision(&original),
        "test.recovery",
    )
    .expect("journal");
    exchange_paths(staging.path(), &target).expect("simulated committed exchange");
    let staging_path = staging.keep().expect("retain crash staging").1;

    recover_source_transactions(temp.path()).expect("first recovery");
    recover_source_transactions(temp.path()).expect("second recovery");
    assert_eq!(fs::read(&target).expect("target"), b"desired\n");
    assert!(!staging_path.exists());
}

#[test]
fn completed_exchange_recovery_accepts_an_already_removed_staging_file() {
    let temp = test_project(false);
    let target = entities_path(temp.path(), "plan");
    let original = fs::read(&target).expect("original");
    let staging =
        tempfile::NamedTempFile::new_in(target.parent().expect("parent")).expect("staging");
    fs::write(staging.path(), b"desired\n").expect("staging bytes");
    prepare_source_journal(
        temp.path(),
        &target,
        staging.path(),
        b"desired\n",
        &revision(&original),
        "test.recovery_without_staging",
    )
    .expect("journal");
    exchange_paths(staging.path(), &target).expect("simulated exchange");
    let staging_path = staging.keep().expect("retain staging").1;
    fs::remove_file(&staging_path).expect("simulated durable staging cleanup");

    recover_source_transactions(temp.path()).expect("completed recovery");

    assert_eq!(fs::read(&target).expect("target"), b"desired\n");
    assert_eq!(
        fs::read_dir(temp.path().join("build/.cad-transactions"))
            .expect("transactions")
            .count(),
        0
    );
}

#[test]
fn completed_delete_recovery_is_idempotent() {
    let temp = test_project(false);
    let relative = "comments/plan.ndjson";
    let target = temp.path().join(relative);
    fs::create_dir_all(target.parent().expect("comments parent")).expect("comments dir");
    fs::write(&target, b"delete me\n").expect("comment source");
    let placeholder = tempfile::NamedTempFile::new_in(target.parent().expect("parent"))
        .expect("staging placeholder");
    let (_, staging) = placeholder.keep().expect("staging path");
    fs::remove_file(&staging).expect("vacate staging path");
    prepare_delete_journal(
        temp.path(),
        &target,
        &staging,
        &revision(b"delete me\n"),
        "test.delete_recovery",
    )
    .expect("delete journal");
    fs::rename(&target, &staging).expect("simulated delete publish");

    recover_source_transactions(temp.path()).expect("first delete recovery");
    recover_source_transactions(temp.path()).expect("second delete recovery");

    assert!(!target.exists());
    assert!(!staging.exists());
    assert_eq!(
        fs::read_dir(temp.path().join("build/.cad-transactions"))
            .expect("transactions")
            .count(),
        0
    );
}

#[test]
fn history_recovery_commits_source_published_before_index_update() {
    let temp = test_project(false);
    let relative = "drawings/plan/entities.ndjson";
    let path = temp.path().join(relative);
    let before = read_history_file(temp.path(), relative).expect("before source");
    let permissions = before.permissions.clone().expect("permissions");
    let desired = b"desired history bytes\n".to_vec();
    let mut stage = stage_history_transaction(
        temp.path(),
        "plan",
        "drawing",
        "test.crash_after_publish",
        &[],
        std::slice::from_ref(&before),
    )
    .expect("history stage");
    stage
        .prepare_after(&[HistoryFileInput {
            relative_path: relative.to_owned(),
            exists: true,
            bytes: desired.clone(),
            permissions: Some(permissions.clone()),
        }])
        .expect("after snapshot");
    stage.prepare_commit_journal().expect("commit journal");
    SourceTransaction::new(temp.path(), "test.crash_after_publish")
        .expect("source transaction")
        .replace(relative, &desired, &revision(&before.bytes), &permissions)
        .expect("source publish");
    stage.preserve_for_recovery();

    recover_source_transactions(temp.path()).expect("history recovery");
    recover_source_transactions(temp.path()).expect("idempotent history recovery");

    assert_eq!(fs::read(path).expect("desired source"), desired);
    let state = list_drawing_history(temp.path(), "plan").expect("history state");
    assert_eq!(state.undo.len(), 1);
    assert!(state.redo.is_empty());
}

#[test]
fn history_recovery_aborts_a_journal_when_source_is_still_expected() {
    let temp = test_project(false);
    let relative = "drawings/plan/entities.ndjson";
    let before = read_history_file(temp.path(), relative).expect("before source");
    let mut stage = stage_history_transaction(
        temp.path(),
        "plan",
        "drawing",
        "test.crash_before_publish",
        &[],
        std::slice::from_ref(&before),
    )
    .expect("history stage");
    stage
        .prepare_after(&[HistoryFileInput {
            relative_path: relative.to_owned(),
            exists: true,
            bytes: b"unpublished desired\n".to_vec(),
            permissions: before.permissions.clone(),
        }])
        .expect("after snapshot");
    let history_id = stage.history_id().to_owned();
    stage.prepare_commit_journal().expect("commit journal");
    stage.preserve_for_recovery();

    recover_source_transactions(temp.path()).expect("abort recovery");

    assert_eq!(
        fs::read(temp.path().join(relative)).expect("expected source"),
        before.bytes
    );
    assert!(
        !temp
            .path()
            .join("build/.cad-history/entries")
            .join(history_id)
            .exists()
    );
    assert!(
        list_drawing_history(temp.path(), "plan")
            .expect("history state")
            .undo
            .is_empty()
    );
}

#[test]
fn history_recovery_finishes_undo_published_before_index_update() {
    let temp = test_project(false);
    let original = fs::read(entities_path(temp.path(), "plan")).expect("original source");
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    let root = history_root(temp.path(), "plan").expect("history root");
    let index = read_history_index(&root).expect("history index");
    let history_id = index.undo.last().cloned().expect("undo entry");
    let metadata = history_entry(&root, &history_id).expect("metadata");
    let file = metadata.files.first().expect("source snapshot");
    let current = read_history_file(temp.path(), &file.relative_path).expect("current source");
    let desired = history_snapshot_input(&root, &history_id, file, true).expect("before snapshot");
    write_history_transaction_journal(
        &root,
        &HistoryTransactionJournal {
            history_id: history_id.clone(),
            transaction: HistoryTransactionKind::Restore { undo: true },
        },
    )
    .expect("restore journal");
    publish_history_file(temp.path(), &desired, &current).expect("source restore");

    recover_source_transactions(temp.path()).expect("undo recovery");

    assert_eq!(
        fs::read(entities_path(temp.path(), "plan")).expect("restored source"),
        original
    );
    let state = list_drawing_history(temp.path(), "plan").expect("history state");
    assert!(state.undo.is_empty());
    assert_eq!(state.redo.len(), 1);
    assert_eq!(state.redo[0].history_id, history_id);
}

#[test]
fn recovery_rejects_an_external_staging_path_without_touching_it() {
    let temp = test_project(false);
    let target = entities_path(temp.path(), "plan");
    let original = fs::read(&target).expect("original");
    let staging =
        tempfile::NamedTempFile::new_in(target.parent().expect("parent")).expect("staging");
    fs::write(staging.path(), b"desired\n").expect("staging bytes");
    let transaction = prepare_source_journal(
        temp.path(),
        &target,
        staging.path(),
        b"desired\n",
        &revision(&original),
        "test.recovery",
    )
    .expect("journal");
    let external = tempfile::NamedTempFile::new().expect("external");
    fs::write(external.path(), b"do not delete").expect("external bytes");
    let manifest_path = transaction.join("manifest.json");
    let mut journal: SourceTransactionJournal =
        serde_json::from_slice(&fs::read(&manifest_path).expect("manifest")).expect("journal");
    journal.staging = external.path().to_string_lossy().into_owned();
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&journal).expect("journal JSON"),
    )
    .expect("malicious journal");

    assert!(matches!(
        recover_source_transactions(temp.path()),
        Err(EditError::HistoryCorrupt(_))
    ));
    assert_eq!(
        fs::read(external.path()).expect("external"),
        b"do not delete"
    );
    assert_eq!(fs::read(&target).expect("target"), original);
}

use std::fs;

#[test]
fn editor_state_rejects_entities_changed_after_project_load() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).unwrap();
    let before = editor_state(&project, "plan").unwrap();
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: before.entities[0]["id"].as_str().unwrap().to_owned(),
            delta: [1000.0, 0.0],
            duplicate: false,
        },
    );

    assert!(matches!(
        editor_state(&project, "plan"),
        Err(EditError::RevisionConflict)
    ));
    let fresh = cad_model::load_project(temp.path()).unwrap();
    let state = editor_state(&fresh, "plan").unwrap();
    assert_eq!(state.entities[0]["p1"], serde_json::json!([1000.0, 0.0]));
    assert_ne!(state.revision, before.revision);
}

#[test]
fn editor_state_tracks_exact_bytes_after_format_only_changes() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).unwrap();
    let before = editor_state(&project, "plan").unwrap();
    let path = entities_path(temp.path(), "plan");
    let reformatted = fs::read_to_string(&path)
        .unwrap()
        .trim_end_matches('\n')
        .replace('\n', "\r\n");
    fs::write(&path, &reformatted).unwrap();

    let after = editor_state(&project, "plan").unwrap();
    assert_eq!(after.entities, before.entities);
    assert_ne!(after.revision, before.revision);
    assert_eq!(after.revision, revision(reformatted.as_bytes()));

    fs::write(&path, "incomplete external edit").unwrap();
    assert!(matches!(
        editor_state(&project, "plan"),
        Err(EditError::RevisionConflict)
    ));
}

#[test]
fn applies_atomic_translate_and_preserves_other_raw_lines() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).expect("project");
    let state = editor_state(&project, "plan").expect("editor state");
    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: state.revision,
            operation: EditOperation::Translate {
                entity_id: "ent_01JZ0000000000000000000000".to_owned(),
                delta: [5.0, 2.0],
                duplicate: false,
            },
        },
    )
    .expect("translate");
    let text = fs::read_to_string(entities_path(temp.path(), "plan")).expect("entities");
    assert!(text.lines().next().expect("line").contains("[5.0,2.0]"));
    assert!(text.contains("  \"type\": \"line\""));
    assert_eq!(
        result.entity_id.as_deref(),
        Some("ent_01JZ0000000000000000000000")
    );
}

#[test]
fn preserves_crlf_unrelated_lines_and_trailing_newline_policy_for_all_edits() {
    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    let original = fs::read_to_string(&path).expect("entities");
    let crlf_without_trailing = original.trim_end_matches('\n').replace('\n', "\r\n");
    fs::write(&path, &crlf_without_trailing).expect("CRLF entities");
    let formatted_line = crlf_without_trailing
        .split("\r\n")
        .nth(1)
        .expect("formatted line")
        .to_owned();

    let mut replacement = editor_state(
        &cad_model::load_project(temp.path()).expect("project"),
        "plan",
    )
    .expect("state")
    .entities[0]
        .clone();
    replacement["p2"] = serde_json::json!([12.0, 0.0]);
    apply_test_edit(
        temp.path(),
        EditOperation::Replace {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            entity: replacement,
        },
    );
    assert!(
        fs::read_to_string(&path)
            .expect("replace output")
            .contains(&formatted_line)
    );

    let created = apply_test_edit(
        temp.path(),
        EditOperation::Create {
            entity: serde_json::json!({
                "type": "point",
                "layer": "0-1",
                "at": [2.0, 3.0]
            }),
        },
    )
    .entity_id
    .expect("created id");
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: true,
        },
    );
    apply_test_edit(temp.path(), EditOperation::Delete { entity_id: created });

    let output = fs::read_to_string(&path).expect("final output");
    assert!(!output.ends_with('\n'));
    assert!(output.contains(&formatted_line));
    assert!(
        output
            .as_bytes()
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'\n')
            .all(|(index, _)| index > 0 && output.as_bytes()[index - 1] == b'\r')
    );
    assert_eq!(output.matches("\r\n").count(), output.lines().count() - 1);
}

#[test]
fn rejects_stale_revision_and_locked_layer() {
    let temp = test_project(false);
    let request = DrawingEditRequest {
        drawing: "plan".to_owned(),
        expected_revision: "stale".to_owned(),
        operation: EditOperation::Delete {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
        },
    };
    assert!(matches!(
        apply_edit(temp.path(), &request),
        Err(EditError::RevisionConflict)
    ));

    let locked = test_project(true);
    let project = cad_model::load_project(locked.path()).expect("project");
    let state = editor_state(&project, "plan").expect("state");
    let mut request = request;
    request.expected_revision = state.revision;
    assert!(matches!(
        apply_edit(locked.path(), &request),
        Err(EditError::LayerNotEditable(_))
    ));
}

#[test]
fn concurrent_edits_from_one_revision_allow_only_one_publish() {
    use std::sync::{Arc, Barrier};

    let temp = test_project(false);
    let root = Arc::new(temp.path().to_path_buf());
    let project = cad_model::load_project(root.as_ref()).expect("project");
    let revision = editor_state(&project, "plan").expect("state").revision;
    let barrier = Arc::new(Barrier::new(3));
    let handles = [false, true].map(|duplicate| {
        let root = Arc::clone(&root);
        let revision = revision.clone();
        let barrier = Arc::clone(&barrier);
        std::thread::spawn(move || {
            barrier.wait();
            apply_edit(
                root.as_ref(),
                &DrawingEditRequest {
                    drawing: "plan".to_owned(),
                    expected_revision: revision,
                    operation: EditOperation::Translate {
                        entity_id: "ent_01JZ0000000000000000000000".to_owned(),
                        delta: [if duplicate { 2.0 } else { 1.0 }, 0.0],
                        duplicate,
                    },
                },
            )
        })
    });
    barrier.wait();
    let results = handles.map(|handle| handle.join().expect("edit thread"));

    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(EditError::RevisionConflict)))
            .count(),
        1
    );
}

#[test]
fn creates_entity_with_backend_ulid() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).expect("project");
    let state = editor_state(&project, "plan").expect("state");
    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: state.revision,
            operation: EditOperation::Create {
                entity: serde_json::json!({
                    "type": "point",
                    "layer": "0-1",
                    "at": [2.0, 3.0]
                }),
            },
        },
    )
    .expect("create");
    assert!(
        result
            .entity_id
            .as_deref()
            .is_some_and(|id| id.starts_with("ent_"))
    );
    assert_eq!(
        cad_model::load_project(temp.path())
            .expect("reloaded")
            .drawings[0]
            .entities
            .len(),
        3
    );
}

#[test]
fn updates_layout_as_a_history_transaction() {
    let temp = test_project(false);
    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: layout_revision(temp.path(), "plan").expect("layout revision"),
            operation: EditOperation::UpdateLayout {
                layout: "default".to_owned(),
                properties: serde_json::json!({"scale": "1/50"}),
            },
        },
    )
    .expect("layout update");
    assert_eq!(result.operation, "update_layout");
    let project = cad_model::load_project(temp.path()).expect("project should reload");
    assert_eq!(project.drawings[0].layouts.layouts["default"].scale, "1/50");
    assert!(temp.path().join("drawings/plan/layouts.toml").exists());
}

#[test]
fn updates_block_definition_as_a_history_transaction() {
    let temp = test_project(false);
    fs::create_dir_all(temp.path().join("blocks/door")).expect("block directory");
    fs::write(
        temp.path().join("blocks/door/definition.toml"),
        "schema_version = \"0.3\"\nname = \"Door\"\nbase_point = [0.0, 0.0]\n",
    )
    .expect("definition");
    fs::write(temp.path().join("blocks/door/entities.ndjson"), "").expect("block entities");
    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: block_definition_revision(temp.path(), "door")
                .expect("block revision"),
            operation: EditOperation::UpdateBlockDefinition {
                block: "door".to_owned(),
                properties: serde_json::json!({"name": "Door Updated"}),
            },
        },
    )
    .expect("block update");
    assert_eq!(result.operation, "update_block_definition");
    let project = cad_model::load_project(temp.path()).expect("project should reload");
    assert_eq!(project.blocks["door"].config.name, "Door Updated");
    let history = list_drawing_history(temp.path(), "plan").expect("history state");
    assert_eq!(history.undo.last().expect("block history").scope, "project");
}

#[test]
fn layout_and_block_updates_reject_stale_target_revisions() {
    let temp = test_project(false);
    let stale_layout = layout_revision(temp.path(), "plan").expect("layout revision");
    fs::write(
        temp.path().join("drawings/plan/layouts.toml"),
        "schema_version = \"0.3\"\nactive_layout = \"default\"\n\n[layouts.default]\nname = \"default\"\npaper = \"A3\"\norientation = \"landscape\"\nscale = \"1/50\"\norigin = [0.0, 0.0]\nmargins = [0.0, 0.0, 0.0, 0.0]\n",
    )
    .expect("external layout update");
    let layout_result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: stale_layout,
            operation: EditOperation::UpdateLayout {
                layout: "default".to_owned(),
                properties: serde_json::json!({"scale": "1/25"}),
            },
        },
    );
    assert!(matches!(layout_result, Err(EditError::RevisionConflict)));

    fs::create_dir_all(temp.path().join("blocks/door")).expect("block directory");
    let definition = temp.path().join("blocks/door/definition.toml");
    fs::write(
        &definition,
        "schema_version = \"0.3\"\nname = \"Door\"\nbase_point = [0.0, 0.0]\n",
    )
    .expect("definition");
    fs::write(temp.path().join("blocks/door/entities.ndjson"), "").expect("entities");
    let stale_block = block_definition_revision(temp.path(), "door").expect("block revision");
    fs::write(
        &definition,
        "schema_version = \"0.3\"\nname = \"External\"\nbase_point = [0.0, 0.0]\n",
    )
    .expect("external block update");
    let block_result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: stale_block,
            operation: EditOperation::UpdateBlockDefinition {
                block: "door".to_owned(),
                properties: serde_json::json!({"name": "Local"}),
            },
        },
    );
    assert!(matches!(block_result, Err(EditError::RevisionConflict)));
}

#[test]
fn snap_index_finds_point_and_segment_snap_modes() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).expect("project");
    let index = SnapIndex::build(&project, "plan").expect("index");
    assert_eq!(
        index
            .query([0.1, 0.1], 1.0, &[SnapKind::Endpoint])
            .map(|value| value.kind),
        Some(SnapKind::Endpoint)
    );
    assert_eq!(
        index
            .query([5.0, 0.1], 1.0, &[SnapKind::Midpoint])
            .map(|value| value.kind),
        Some(SnapKind::Midpoint)
    );
    assert_eq!(
        index
            .query([5.0, 0.0], 1.0, &[SnapKind::Intersection])
            .map(|value| value.point),
        Some([5.0, 0.0])
    );
    assert_eq!(
        index
            .query([3.0, 0.2], 1.0, &[SnapKind::Nearest])
            .map(|value| value.point),
        Some([3.0, 0.0])
    );
    assert_eq!(
        index
            .query_with_reference(
                [3.0, 0.2],
                1.0,
                &[SnapKind::Perpendicular],
                Some([3.0, 4.0]),
            )
            .map(|value| value.point),
        Some([3.0, 0.0])
    );
    assert_eq!(
        index
            .query([0.05, 0.0], 1.0, &[SnapKind::Endpoint, SnapKind::Nearest],)
            .map(|value| value.kind),
        Some(SnapKind::Endpoint)
    );
    assert_eq!(
        index
            .query(
                [5.05, 0.05],
                1.0,
                &[SnapKind::Intersection, SnapKind::Nearest],
            )
            .map(|value| value.kind),
        Some(SnapKind::Intersection)
    );
    assert_eq!(
        index
            .query_with_reference(
                [3.0, 0.05],
                1.0,
                &[SnapKind::Perpendicular, SnapKind::Nearest],
                Some([3.0, 4.0]),
            )
            .map(|value| value.kind),
        Some(SnapKind::Perpendicular)
    );
    assert_eq!(
        index
            .query([3.0, 0.05], 1.0, &[SnapKind::Nearest])
            .map(|value| value.kind),
        Some(SnapKind::Nearest)
    );
}

#[test]
fn arc_angle_membership_preserves_direction_and_full_sweeps() {
    assert!(angle_on_arc(0.0, 90.0, 0.0));
    assert!(!angle_on_arc(180.0, 90.0, 0.0));
    assert!(!angle_on_arc(270.0, 90.0, 0.0));

    for quadrant in [0.0, 90.0, 180.0, 270.0] {
        assert!(angle_on_arc(quadrant, 0.0, 360.0));
        assert!(angle_on_arc(quadrant, 360.0, 0.0));
    }

    assert!(angle_on_arc(0.0, 350.0, 370.0));
    assert!(!angle_on_arc(180.0, 350.0, 370.0));
    assert!(angle_on_arc(0.0, 10.0, -10.0));
    assert!(!angle_on_arc(180.0, 10.0, -10.0));
    assert!(angle_on_arc(10.0, 10.0, 10.0));
    assert!(!angle_on_arc(0.0, 10.0, 10.0));
}

#[test]
fn batch_applies_all_operations_and_rolls_back_on_failure() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).expect("project");
    let state = editor_state(&project, "plan").expect("state");
    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: state.revision,
            operation: EditOperation::Batch {
                operations: vec![EditOperation::TranslateMany {
                    entity_ids: vec![
                        "ent_01JZ0000000000000000000000".to_owned(),
                        "ent_01JZ0000000000000000000001".to_owned(),
                    ],
                    delta: [1.0, 2.0],
                    duplicate: false,
                }],
            },
        },
    )
    .expect("batch");
    assert_eq!(result.operation, "batch");
    assert_eq!(result.entity_ids.len(), 2);

    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    let before = fs::read(&path).expect("before");
    let project = cad_model::load_project(temp.path()).expect("project");
    let revision = editor_state(&project, "plan").expect("state").revision;
    assert!(matches!(
        apply_edit(
            temp.path(),
            &DrawingEditRequest {
                drawing: "plan".to_owned(),
                expected_revision: revision,
                operation: EditOperation::Batch {
                    operations: vec![
                        EditOperation::TranslateMany {
                            entity_ids: vec![
                                "ent_01JZ0000000000000000000000".to_owned(),
                                "ent_01JZ0000000000000000000001".to_owned(),
                            ],
                            delta: [1.0, 0.0],
                            duplicate: false,
                        },
                        EditOperation::Delete {
                            entity_id: "ent_01JZ0000000000000000000099".to_owned(),
                        },
                    ],
                },
            },
        ),
        Err(EditError::EntityNotFound(_))
    ));
    assert_eq!(fs::read(path).expect("after"), before);
}

#[test]
fn rotate_mirror_offset_trim_and_extend_update_line_geometry() {
    let temp = test_project(false);
    let result = apply_test_edit(
        temp.path(),
        EditOperation::Rotate {
            entity_ids: vec!["ent_01JZ0000000000000000000000".to_owned()],
            center: [0.0, 0.0],
            angle_deg: 90.0,
        },
    );
    assert_eq!(result.operation, "rotate");
    let entity = &cad_model::load_project(temp.path())
        .expect("project")
        .drawings[0]
        .entities[0]
        .entity;
    assert!((entity_point(entity, "p2")[0]).abs() < 1e-9);
    assert!((entity_point(entity, "p2")[1] - 10.0).abs() < 1e-9);

    let temp = test_project(false);
    apply_test_edit(
        temp.path(),
        EditOperation::Mirror {
            entity_ids: vec!["ent_01JZ0000000000000000000000".to_owned()],
            axis_start: [0.0, 0.0],
            axis_end: [0.0, 1.0],
        },
    );
    let entity = &cad_model::load_project(temp.path())
        .expect("project")
        .drawings[0]
        .entities[0]
        .entity;
    assert!((entity_point(entity, "p2")[0] + 10.0).abs() < 1e-9);

    let temp = test_project(false);
    apply_test_edit(
        temp.path(),
        EditOperation::Offset {
            entity_ids: vec!["ent_01JZ0000000000000000000000".to_owned()],
            distance: 2.0,
        },
    );
    let entity = &cad_model::load_project(temp.path())
        .expect("project")
        .drawings[0]
        .entities[0]
        .entity;
    assert!((entity_point(entity, "p1")[1]).abs() < 1e-9);
    let project = cad_model::load_project(temp.path()).unwrap();
    assert!(
        (entity_point(&project.drawings[0].entities.last().unwrap().entity, "p1")[1] - 2.0).abs()
            < 1e-9
    );

    let temp = test_project(false);
    apply_test_edit(
        temp.path(),
        EditOperation::Trim {
            target_entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            cutter_entity_id: "ent_01JZ0000000000000000000001".to_owned(),
            pick_point: [8.0, 0.0],
        },
    );
    let entity = &cad_model::load_project(temp.path())
        .expect("project")
        .drawings[0]
        .entities[0]
        .entity;
    assert!((entity_point(entity, "p2")[0] - 5.0).abs() < 1e-9);

    let temp = test_project(false);
    fs::write(
        entities_path(temp.path(), "plan"),
        concat!(
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000000\",\"type\":\"line\",\"layer\":\"0-1\",\"p1\":[0.0,0.0],\"p2\":[2.0,0.0]}\n",
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000001\",\"type\":\"line\",\"layer\":\"0-1\",\"p1\":[5.0,-5.0],\"p2\":[5.0,5.0]}\n",
        ),
    )
    .expect("entities");
    apply_test_edit(
        temp.path(),
        EditOperation::Extend {
            target_entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            boundary_entity_id: "ent_01JZ0000000000000000000001".to_owned(),
            pick_point: [2.0, 0.0],
        },
    );
    let entity = &cad_model::load_project(temp.path())
        .expect("project")
        .drawings[0]
        .entities[0]
        .entity;
    assert!((entity_point(entity, "p2")[0] - 5.0).abs() < 1e-9);
}

#[test]
fn rejects_duplicate_selection_ids_without_publishing() {
    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    let before = fs::read(&path).expect("before");
    let project = cad_model::load_project(temp.path()).expect("project");
    let revision = editor_state(&project, "plan").expect("state").revision;
    assert!(matches!(
        apply_edit(
            temp.path(),
            &DrawingEditRequest {
                drawing: "plan".to_owned(),
                expected_revision: revision,
                operation: EditOperation::DeleteMany {
                    entity_ids: vec![
                        "ent_01JZ0000000000000000000000".to_owned(),
                        "ent_01JZ0000000000000000000000".to_owned(),
                    ],
                },
            },
        ),
        Err(EditError::InvalidEntity(_))
    ));
    assert_eq!(fs::read(path).expect("after"), before);
}

#[test]
fn previews_endpoint_stretch_and_rectangle_without_writing() {
    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    let before = fs::read(&path).unwrap();
    let request = DrawingEditRequest {
        drawing: "plan".into(),
        expected_revision: revision(&before),
        operation: EditOperation::Endpoint {
            entity_id: "ent_01JZ0000000000000000000000".into(),
            vertex_index: 1,
            to: [20., 0.],
        },
    };
    let preview = preview_edit(temp.path(), &request).unwrap();
    assert_eq!(preview.entities[0]["p2"], serde_json::json!([20., 0.]));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!temp.path().join("build/.cad-history").exists());
    apply_edit(temp.path(), &request).unwrap();
    apply_test_edit(
        temp.path(),
        EditOperation::Stretch {
            entity_ids: vec!["ent_01JZ0000000000000000000000".into()],
            min: [19., -1.],
            max: [21., 1.],
            delta: [300., 0.],
        },
    );
    let project = cad_model::load_project(temp.path()).unwrap();
    assert_eq!(
        entity_point(&project.drawings[0].entities[0].entity, "p1"),
        [0., 0.]
    );
    assert_eq!(
        entity_point(&project.drawings[0].entities[0].entity, "p2"),
        [320., 0.]
    );
    apply_test_edit(
        temp.path(),
        EditOperation::Rectangle {
            layer: "0-1".into(),
            pen: None,
            p1: [0., 0.],
            p2: [100., 200.],
        },
    );
    let project = cad_model::load_project(temp.path()).unwrap();
    assert!(matches!(
        project.drawings[0].entities.last().unwrap().entity,
        Entity::Polyline { closed: true, .. }
    ));
}

#[test]
fn rectangle_pen_is_preserved_checked_and_undoable() {
    let temp = test_project(false);
    let mut source = cad_model::load_project(temp.path()).unwrap();
    source.styles.pens.insert(
        "picked".into(),
        cad_model::PenStyleDef {
            color: source.styles.colors.keys().next().unwrap().clone(),
            line_type: source.styles.line_types.keys().next().unwrap().clone(),
            line_width: 0.4,
        },
    );
    fs::write(
        temp.path().join("rules/styles.toml"),
        toml::to_string(&source.styles).unwrap(),
    )
    .unwrap();
    assert!(cad_check::check_project(temp.path()).is_ok());
    let path = entities_path(temp.path(), "plan");
    let before = fs::read(&path).unwrap();
    let legacy: EditOperation = serde_json::from_value(
        serde_json::json!({"kind":"rectangle","layer":"0-1","p1":[0,0],"p2":[10,20]}),
    )
    .unwrap();
    assert!(matches!(legacy, EditOperation::Rectangle { pen: None, .. }));
    let revision = editor_state(&cad_model::load_project(temp.path()).unwrap(), "plan")
        .unwrap()
        .revision;
    let request = DrawingEditRequest {
        drawing: "plan".into(),
        expected_revision: revision,
        operation: EditOperation::Rectangle {
            layer: "0-1".into(),
            pen: Some("picked".into()),
            p1: [0., 0.],
            p2: [10., 20.],
        },
    };
    preview_edit(temp.path(), &request).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    let applied = apply_edit(temp.path(), &request).unwrap();
    let current = cad_model::load_project(temp.path()).unwrap();
    assert_eq!(
        current.drawings[0].entities.last().unwrap().entity.pen(),
        Some("picked")
    );
    assert!(cad_check::check_project(temp.path()).is_ok());
    let saved = fs::read(&path).unwrap();
    assert!(
        apply_edit(
            temp.path(),
            &DrawingEditRequest {
                expected_revision: applied.revision,
                operation: EditOperation::Rectangle {
                    layer: "0-1".into(),
                    pen: Some("missing".into()),
                    p1: [20., 0.],
                    p2: [30., 20.]
                },
                ..request
            }
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
    undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".into(),
            expected_files: list_drawing_history(temp.path(), "plan")
                .unwrap()
                .current_files,
        },
    )
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn preview_source_token_rejects_changed_rules() {
    let temp = test_project(false);
    let project = cad_model::load_project(temp.path()).unwrap();
    let state = editor_state(&project, "plan").unwrap();
    let operation = EditOperation::Endpoint {
        entity_id: state.entities[0]["id"].as_str().unwrap().into(),
        vertex_index: 1,
        to: [20., 0.],
    };
    let preview = preview_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".into(),
            expected_revision: state.revision.clone(),
            operation: operation.clone(),
        },
    )
    .unwrap();
    let path = temp.path().join("rules/layers.toml");
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(b"\n# external edit\n");
    fs::write(path, bytes).unwrap();
    let entities = fs::read(entities_path(temp.path(), "plan")).unwrap();
    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".into(),
            expected_revision: state.revision,
            operation: EditOperation::SourceChecked {
                operation: Box::new(operation),
                expected_files: preview.source_files,
            },
        },
    );
    assert!(matches!(result, Err(EditError::RevisionConflict)));
    assert_eq!(
        fs::read(entities_path(temp.path(), "plan")).unwrap(),
        entities
    );
}

#[test]
fn stretch_bounds_compose_nested_rotations_and_text_layout_extent() {
    let temp = test_project(false);
    let mut project = cad_model::load_project(temp.path()).unwrap();
    project.styles.pens.insert(
        "picked".into(),
        cad_model::PenStyleDef {
            color: project.styles.colors.keys().next().unwrap().clone(),
            line_type: project.styles.line_types.keys().next().unwrap().clone(),
            line_width: 0.25,
        },
    );
    let line = project.drawings[0].entities[0].entity.clone();
    let block = |name: &str, entity: Entity| cad_model::BlockDefinition {
        id: name.into(),
        config: cad_model::BlockDefinitionConfig {
            schema_version: cad_model::CURRENT_SCHEMA_VERSION.into(),
            name: name.into(),
            base_point: [0., 0.],
        },
        entities: vec![EntityRecord { line: 1, entity }],
    };
    project.blocks.insert("inner".into(), block("inner", line));
    let mut inserted = Vec::new();
    let mut raw = Vec::new();
    apply_operation(
        &EditOperation::InsertBlock {
            block: "inner".into(),
            layer: "0-1".into(),
            pen: Some("picked".into()),
            at: [0., 0.],
            rotation_deg: 0.,
            scale: 1.,
            mirror_x: true,
            mirror_y: true,
            entity_id: None,
        },
        &project,
        &mut inserted,
        &mut raw,
    )
    .unwrap();
    assert_eq!(inserted[0].pen(), Some("picked"));
    assert!(matches!(
        inserted[0],
        Entity::BlockRef {
            mirror_x: true,
            mirror_y: true,
            ..
        }
    ));
    let reference = |name: &str| {
        create_entity(serde_json::json!({"schema_version":cad_model::CURRENT_SCHEMA_VERSION,"type":"block_ref","layer":"0-1","block":name,"at":[0,0],"scale":1,"rotation_deg":45,"mirror_x":false,"mirror_y":false})).unwrap()
    };
    project
        .blocks
        .insert("outer".into(), block("outer", reference("inner")));
    let bbox = geometry_edit::stretch_bbox(&project, &reference("outer"), &mut BTreeSet::new())
        .unwrap()
        .unwrap();
    assert!(bbox.max[0].abs() < 1e-8);
    assert!((bbox.max[1] - 10.).abs() < 1e-8);
    let text=create_entity(serde_json::json!({"schema_version":cad_model::CURRENT_SCHEMA_VERSION,"type":"text","layer":"0-1","style":"note","at":[0,0],"rotation_deg":0,"mirror_y":false,"value":"long text"})).unwrap();
    assert!(
        geometry_edit::stretch_bbox(&project, &text, &mut BTreeSet::new())
            .unwrap()
            .is_none()
    );
    project.styles.text_styles.insert(
        "note".into(),
        cad_model::TextStyleDef {
            font_family: "sans-serif".into(),
            height: 10.,
            width: 5.,
            spacing: 1.,
            align: cad_model::TextAlign::Left,
        },
    );
    let bbox = geometry_edit::stretch_bbox(&project, &text, &mut BTreeSet::new())
        .unwrap()
        .unwrap();
    assert_eq!(bbox.min, [0., 0.]);
    assert_eq!(bbox.max, [53., 10.]);
}

#[test]
fn associated_dimension_follows_stretch_and_requires_resolution_on_delete() {
    let temp = test_project(false);
    let styles_path = temp.path().join("rules/styles.toml");
    let mut styles = fs::read_to_string(&styles_path).unwrap();
    styles.push_str("\n[text_styles.note]\nfont_family = \"sans-serif\"\nheight = 10\nwidth = 5\nspacing = 0\nalign = \"left\"\n[dimension_styles.dim]\ntext_style = \"note\"\narrow_size = 2\nextension_gap = 1\nprecision = 0\nunit = \"mm\"\n");
    fs::write(styles_path, styles).unwrap();
    let id = "ent_01JZ0000000000000000000000";
    let created = apply_test_edit(
        temp.path(),
        EditOperation::Create {
            entity: serde_json::json!({"schema_version":cad_model::CURRENT_SCHEMA_VERSION,"type":"dimension","layer":"0-1","style":"dim","p1":[0,0],"p2":[10,0],"offset":2,"text_rotation_deg":0,"text_mirror_y":false,"value":null,"measurement":{"kind":"aligned","first":{"kind":"entity","entity_id":id,"feature":"start"},"second":{"kind":"entity","entity_id":id,"feature":"end"}}}),
        },
    );
    apply_test_edit(
        temp.path(),
        EditOperation::Stretch {
            entity_ids: vec![id.into()],
            min: [9., -1.],
            max: [11., 1.],
            delta: [300., 0.],
        },
    );
    let project = cad_model::load_project(temp.path()).unwrap();
    let d = &project.drawings[0]
        .entities
        .iter()
        .find(|r| r.entity.id().as_str() == created.entity_ids[0])
        .unwrap()
        .entity;
    let evaluation = cad_model::evaluate_dimension(&project, d).unwrap();
    assert!((evaluation.measured - 310.0).abs() < 1e-9);
    let state = editor_state(&project, "plan").unwrap();
    let operation = EditOperation::Delete {
        entity_id: id.into(),
    };
    let preview = preview_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".into(),
            expected_revision: state.revision.clone(),
            operation: operation.clone(),
        },
    )
    .unwrap();
    assert_eq!(preview.dimension_impacts, created.entity_ids);
    let failed = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".into(),
            expected_revision: state.revision,
            operation: operation.clone(),
        },
    );
    assert!(failed.is_err());
    apply_test_edit(
        temp.path(),
        EditOperation::ResolveDimensions {
            operation: Box::new(operation),
            resolutions: vec![DimensionResolution {
                entity_id: created.entity_ids[0].clone(),
                action: DimensionResolutionAction::Detach,
            }],
        },
    );
    let project = cad_model::load_project(temp.path()).unwrap();
    let mut d = project.drawings[0]
        .entities
        .iter()
        .find(|r| r.entity.id().as_str() == created.entity_ids[0])
        .unwrap()
        .entity
        .clone();
    assert!(
        cad_model::dimension_anchors_mut(&mut d)
            .iter()
            .all(|a| matches!(a, cad_model::DimensionAnchor::Fixed { .. }))
    );
}

#[test]
fn fillet_chamfer_and_array_have_one_history_entry_per_operation() {
    for (case, operation) in [
        EditOperation::Fillet {
            first_entity_id: "ent_01JZ0000000000000000000000".into(),
            second_entity_id: "ent_01JZ0000000000000000000001".into(),
            first_pick: [0., 0.],
            second_pick: [5., 5.],
            radius: 1.,
        },
        EditOperation::Chamfer {
            first_entity_id: "ent_01JZ0000000000000000000000".into(),
            second_entity_id: "ent_01JZ0000000000000000000001".into(),
            first_pick: [0., 0.],
            second_pick: [5., 5.],
            first_distance: 1.,
            second_distance: 2.,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let temp = test_project(false);
        let path = entities_path(temp.path(), "plan");
        let before = fs::read(&path).unwrap();
        let result = apply_test_edit(temp.path(), operation);
        let project = cad_model::load_project(temp.path()).unwrap();
        if case == 0 {
            let arc = project.drawings[0]
                .entities
                .iter()
                .find_map(|r| {
                    if let Entity::Arc { center, radius, .. } = &r.entity {
                        Some((*center, *radius))
                    } else {
                        None
                    }
                })
                .unwrap();
            assert!((arc.0[0] - 4.).abs() < 1e-9 && (arc.0[1] - 1.).abs() < 1e-9);
            assert_eq!(arc.1, 1.);
        } else {
            assert!(project.drawings[0].entities.iter().any(
                |r| matches!(&r.entity, Entity::Line {p1,p2,..} if *p1 == [4.,0.] && *p2 == [5.,2.])
            ));
        }
        assert_eq!(
            list_drawing_history(temp.path(), "plan")
                .unwrap()
                .undo
                .len(),
            1
        );
        undo_drawing_edit(
            temp.path(),
            &DrawingHistoryRequest {
                drawing: "plan".into(),
                expected_files: current_history_files(temp.path(), "plan").unwrap(),
            },
        )
        .unwrap();
        assert_eq!(fs::read(path).unwrap(), before);
        assert_eq!(result.entity_ids.len(), 3);
        assert!(result.history_id.is_some());
    }
    let temp = test_project(false);
    let before = fs::read(entities_path(temp.path(), "plan")).unwrap();
    let result = apply_test_edit(
        temp.path(),
        EditOperation::RectangularArray {
            entity_ids: vec!["ent_01JZ0000000000000000000000".into()],
            rows: 2,
            columns: 3,
            row_spacing: 10.,
            column_spacing: 20.,
        },
    );
    assert_eq!(result.entity_ids.len(), 5);
    assert_eq!(result.entity_ids.iter().collect::<BTreeSet<_>>().len(), 5);
    let project = cad_model::load_project(temp.path()).unwrap();
    assert!(project.drawings[0].entities.iter().any(
        |r| matches!(&r.entity, Entity::Line {p1,p2,..} if *p1 == [40.,10.] && *p2 == [50.,10.])
    ));
    assert_eq!(
        list_drawing_history(temp.path(), "plan")
            .unwrap()
            .undo
            .len(),
        1
    );
    undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".into(),
            expected_files: current_history_files(temp.path(), "plan").unwrap(),
        },
    )
    .unwrap();
    assert_eq!(
        fs::read(entities_path(temp.path(), "plan")).unwrap(),
        before
    );
}

#[test]
fn transformations_preserve_coordinates_angles_and_mirror_metadata() {
    use serde_json::json;
    let cases = [
        (
            json!({"type":"polyline","points":[[1,2],[3,4]],"closed":false}),
            "/points/1",
            json!([-4, 3]),
            json!([-3, 4]),
        ),
        (
            json!({"type":"arc","center":[1,2],"radius":5,"start_deg":0,"end_deg":90}),
            "/center",
            json!([-2, 1]),
            json!([-1, 2]),
        ),
        (
            json!({"type":"text","at":[1,2],"style":"note","rotation_deg":30,"value":"A"}),
            "/at",
            json!([-2, 1]),
            json!([-1, 2]),
        ),
        (
            json!({"type":"dimension","p1":[1,2],"p2":[3,2],"style":"dim","offset":1,"value":null,"text_rotation_deg":30}),
            "/p1",
            json!([-2, 1]),
            json!([-1, 2]),
        ),
    ];
    for (mut source, field, rotated_point, mirrored_point) in cases {
        source["schema_version"] = json!(cad_model::CURRENT_SCHEMA_VERSION);
        source["id"] = json!("ent_01JZ0000000000000000000000");
        source["layer"] = json!("0-1");
        let entity: Entity = serde_json::from_value(source).unwrap();
        let rotated = serde_json::to_value(rotate_entity(&entity, [0., 0.], 90.).unwrap()).unwrap();
        let mirrored =
            serde_json::to_value(mirror_entity(&entity, [0., 0.], [0., 1.]).unwrap()).unwrap();
        for (actual, expected) in [(&rotated, &rotated_point), (&mirrored, &mirrored_point)] {
            for axis in 0..2 {
                assert!(
                    (actual.pointer(field).unwrap()[axis].as_f64().unwrap()
                        - expected[axis].as_f64().unwrap())
                    .abs()
                        < 1e-9
                );
            }
            assert_eq!(actual["id"], entity.id().as_str());
        }
        let moved = serde_json::to_value(translate_entity(&entity, [5., -2.]).unwrap()).unwrap();
        let original = serde_json::to_value(&entity).unwrap();
        let expected_move = if field == "/points/1" {
            json!([8, 2])
        } else {
            json!([6, 0])
        };
        for axis in 0..2 {
            assert_eq!(
                moved.pointer(field).unwrap()[axis].as_f64(),
                expected_move[axis].as_f64()
            );
        }
        match entity {
            Entity::Arc { .. } => {
                assert_eq!(rotated["start_deg"], 90.);
                assert_eq!(rotated["end_deg"], 180.);
                assert_eq!(mirrored["start_deg"], 180.);
                assert_eq!(mirrored["end_deg"], 90.);
                assert_eq!(moved["radius"], original["radius"]);
            }
            Entity::Text { .. } => {
                assert_eq!(rotated["rotation_deg"], 120.);
                assert_eq!(mirrored["rotation_deg"], 150.);
                assert_eq!(mirrored["mirror_y"], true);
            }
            Entity::Dimension { .. } => {
                assert_eq!(rotated["text_rotation_deg"], 120.);
                assert_eq!(mirrored["text_rotation_deg"], 150.);
                assert_eq!(mirrored["text_mirror_y"], true);
            }
            _ => {}
        }
    }
}

#[test]
fn uniform_scaling_preserves_shape_parameters_styles_and_reference_ids() {
    use serde_json::json;
    let cases = [
        json!({"type":"line","p1":[11,22],"p2":[13,24]}),
        json!({"type":"polyline","points":[[11,22],[13,24]],"closed":false}),
        json!({"type":"circle","center":[11,22],"radius":5}),
        json!({"type":"arc","center":[11,22],"radius":5,"start_deg":10,"end_deg":180}),
        json!({"type":"ellipse","center":[11,22],"radius_x":5,"radius_y":2,"rotation_deg":30,"start_deg":0,"end_deg":360}),
        json!({"type":"curve_solid","center":[11,22],"radius":5,"solid_param":2,"flatness":0.5,"rotation_deg":30,"start_deg":0,"end_deg":360,"encoding_code":1,"fill":"black"}),
        json!({"type":"text","at":[11,22],"rotation_deg":30,"style":"note","value":"manual 123"}),
        json!({"type":"point","at":[11,22],"rotation_deg":30,"scale":1.5}),
        json!({"type":"block_ref","at":[11,22],"rotation_deg":30,"scale":1.5,"mirror_x":true,"block":"door"}),
        json!({"type":"solid","points":[[11,22],[13,24],[14,22]],"fill":"black"}),
        json!({"type":"hatch","loops":[[[11,22],[13,24],[14,22]]],"pattern":"solid","scale":1.5,"angle_deg":30}),
        json!({"type":"dimension","p1":[11,22],"p2":[13,22],"offset":-4,"style":"dim","value":null,"measurement":{"kind":"aligned","first":{"kind":"entity","entity_id":"ent_01JZ0000000000000000000001","feature":"start"},"second":{"kind":"fixed","point":[13,22]}}}),
    ];
    for mut source in cases {
        source["schema_version"] = json!(cad_model::CURRENT_SCHEMA_VERSION);
        source["id"] = json!("ent_01JZ0000000000000000000000");
        source["layer"] = json!("0-1");
        let entity: Entity = serde_json::from_value(source).unwrap();
        let original = serde_json::to_value(&entity).unwrap();
        let result = scale_entity(&entity, [10., 20.], 2.).unwrap();
        validate_entity_geometry(&result).unwrap();
        let scaled = serde_json::to_value(&result).unwrap();
        let coordinate = match entity {
            Entity::Line { .. } | Entity::Dimension { .. } => &scaled["p1"],
            Entity::Polyline { .. } | Entity::Solid { .. } => &scaled["points"][0],
            Entity::Hatch { .. } => &scaled["loops"][0][0],
            Entity::Text { .. } | Entity::Point { .. } | Entity::BlockRef { .. } => &scaled["at"],
            _ => &scaled["center"],
        };
        assert_eq!(coordinate, &json!([12., 24.]));
        for field in [
            "type",
            "id",
            "layer",
            "pen",
            "style",
            "fill",
            "block",
            "rotation_deg",
            "start_deg",
            "end_deg",
            "flatness",
            "encoding_code",
            "value",
            "mirror_x",
            "angle_deg",
        ] {
            assert_eq!(scaled[field], original[field], "field {field}");
        }
        for field in [
            "radius",
            "radius_x",
            "radius_y",
            "solid_param",
            "scale",
            "offset",
        ] {
            if let Some(value) = original[field].as_f64() {
                assert_eq!(scaled[field].as_f64(), Some(value * 2.));
            }
        }
        if matches!(entity, Entity::Dimension { .. }) {
            assert_eq!(
                scaled["measurement"]["first"],
                original["measurement"]["first"]
            );
            assert_eq!(scaled["measurement"]["second"]["point"], json!([16., 24.]));
        }
        let restored = scale_entity(&result, [10., 20.], 0.5).unwrap();
        assert_eq!(restored, entity);
    }
}

#[test]
fn scaling_preview_undo_and_invalid_batches_preserve_source_bytes() {
    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    let before = fs::read(&path).unwrap();
    let revision = editor_state(&cad_model::load_project(temp.path()).unwrap(), "plan")
        .unwrap()
        .revision;
    let request = DrawingEditRequest {
        drawing: "plan".into(),
        expected_revision: revision.clone(),
        operation: EditOperation::Scale {
            entity_ids: vec!["ent_01JZ0000000000000000000000".into()],
            center: [1., 1.],
            factor: 2.,
        },
    };
    let preview = preview_edit(temp.path(), &request).unwrap();
    assert_eq!(preview.entities[0]["p2"], serde_json::json!([19., -1.]));
    assert_eq!(fs::read(&path).unwrap(), before);
    let scaled = apply_edit(temp.path(), &request).unwrap();
    assert_eq!(scaled.operation, "scale");
    assert!(cad_check::check_project(temp.path()).is_ok());
    let history = list_drawing_history(temp.path(), "plan").unwrap();
    undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".into(),
            expected_files: history.current_files,
        },
    )
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    let history = list_drawing_history(temp.path(), "plan").unwrap();
    redo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".into(),
            expected_files: history.current_files,
        },
    )
    .unwrap();
    let after = fs::read(&path).unwrap();
    for factor in [0., -1., f64::INFINITY, f64::MAX] {
        let revision = editor_state(&cad_model::load_project(temp.path()).unwrap(), "plan")
            .unwrap()
            .revision;
        let request = DrawingEditRequest {
            drawing: "plan".into(),
            expected_revision: revision,
            operation: EditOperation::Scale {
                entity_ids: vec!["ent_01JZ0000000000000000000000".into()],
                center: [0., 0.],
                factor,
            },
        };
        assert!(apply_edit(temp.path(), &request).is_err());
        assert_eq!(fs::read(&path).unwrap(), after);
    }
    let revision = editor_state(&cad_model::load_project(temp.path()).unwrap(), "plan")
        .unwrap()
        .revision;
    let invalid_batch = DrawingEditRequest {
        drawing: "plan".into(),
        expected_revision: revision,
        operation: EditOperation::Batch {
            operations: vec![
                request.operation.clone(),
                EditOperation::Scale {
                    entity_ids: vec!["ent_01JZ0000000000000000000000".into()],
                    center: [0., 0.],
                    factor: 0.,
                },
            ],
        },
    };
    assert!(apply_edit(temp.path(), &invalid_batch).is_err());
    assert_eq!(fs::read(&path).unwrap(), after);
    let locked = test_project(true);
    let original = fs::read(entities_path(locked.path(), "plan")).unwrap();
    let revision = editor_state(&cad_model::load_project(locked.path()).unwrap(), "plan")
        .unwrap()
        .revision;
    assert!(
        apply_edit(
            locked.path(),
            &DrawingEditRequest {
                drawing: "plan".into(),
                expected_revision: revision,
                operation: request.operation.clone()
            }
        )
        .is_err()
    );
    assert_eq!(
        fs::read(entities_path(locked.path(), "plan")).unwrap(),
        original
    );
}

#[test]
fn rotating_elliptical_geometry_keeps_the_local_parameter_sweep() {
    for geometry in [
        serde_json::json!({"type":"ellipse","radius_x":100,"radius_y":50}),
        serde_json::json!({"type":"curve_solid","radius":100,"flatness":0.5,"solid_param":0,"encoding_code":101,"fill":"black"}),
    ] {
        for (start, end) in [(0.0, 90.0), (90.0, 0.0), (0.0, 360.0)] {
            let mut source = geometry.clone();
            source["layer"] = serde_json::json!("0-1");
            source["center"] = serde_json::json!([10, 20]);
            source["rotation_deg"] = serde_json::json!(0);
            source["start_deg"] = serde_json::json!(start);
            source["end_deg"] = serde_json::json!(end);
            let entity = create_entity(source).unwrap();
            let rotated = rotate_entity(&entity, [0.0, 0.0], 90.0).unwrap();
            let value = serde_json::to_value(&rotated).unwrap();
            assert_eq!(rotated.id(), entity.id());
            assert_eq!(value["start_deg"], start);
            assert_eq!(value["end_deg"], end);
            let center = entity_point(&rotated, "center");
            let rotation = value["rotation_deg"].as_f64().unwrap();
            for parameter in [start, (start + end) / 2.0, end] {
                let original = cad_model::ellipse_point([10.0, 20.0], 100.0, 50.0, 0.0, parameter);
                let actual = cad_model::ellipse_point(center, 100.0, 50.0, rotation, parameter);
                assert!((actual[0] + original[1]).abs() < 1e-9);
                assert!((actual[1] - original[0]).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn offsets_polyline_segments_at_their_join() {
    let result =
        offset_polyline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false, 1.0).expect("offset");
    assert_eq!(result[0], [0.0, 1.0]);
    assert_eq!(result[1], [9.0, 1.0]);
    assert_eq!(result[2], [9.0, 10.0]);
}

#[test]
fn trims_and_extends_open_polyline_paths() {
    let temp = test_project(false);
    fs::write(
        entities_path(temp.path(), "plan"),
        concat!(
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000000\",\"type\":\"polyline\",\"layer\":\"0-1\",\"points\":[[0.0,0.0],[5.0,0.0],[5.0,5.0]],\"closed\":false}\n",
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000001\",\"type\":\"line\",\"layer\":\"0-1\",\"p1\":[3.0,-5.0],\"p2\":[3.0,5.0]}\n",
        ),
    )
    .expect("entities");
    apply_test_edit(
        temp.path(),
        EditOperation::Trim {
            target_entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            cutter_entity_id: "ent_01JZ0000000000000000000001".to_owned(),
            pick_point: [5.0, 4.0],
        },
    );
    let project = cad_model::load_project(temp.path()).expect("project");
    let entity = &project.drawings[0].entities[0].entity;
    let value = serde_json::to_value(entity).expect("polyline json");
    assert_eq!(value["points"], serde_json::json!([[0.0, 0.0], [3.0, 0.0]]));

    let temp = test_project(false);
    fs::write(
        entities_path(temp.path(), "plan"),
        concat!(
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000000\",\"type\":\"polyline\",\"layer\":\"0-1\",\"points\":[[0.0,0.0],[2.0,0.0],[2.0,2.0]],\"closed\":false}\n",
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000001\",\"type\":\"line\",\"layer\":\"0-1\",\"p1\":[0.0,5.0],\"p2\":[5.0,5.0]}\n",
        ),
    )
    .expect("entities");
    apply_test_edit(
        temp.path(),
        EditOperation::Extend {
            target_entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            boundary_entity_id: "ent_01JZ0000000000000000000001".to_owned(),
            pick_point: [2.0, 2.0],
        },
    );
    let project = cad_model::load_project(temp.path()).expect("project");
    let entity = &project.drawings[0].entities[0].entity;
    let value = serde_json::to_value(entity).expect("polyline json");
    assert_eq!(
        value["points"],
        serde_json::json!([[0.0, 0.0], [2.0, 0.0], [2.0, 5.0]])
    );
}

#[test]
fn records_undo_redo_snapshots_and_survives_reload() {
    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    let before = fs::read(&path).expect("before");
    let result = apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [2.0, 0.0],
            duplicate: false,
        },
    );
    let history_id = result.history_id.clone().expect("history id");
    let current = fs::read(&path).expect("current");
    let state = list_drawing_history(temp.path(), "plan").expect("history state");
    assert_eq!(state.undo.len(), 1);
    assert!(state.redo.is_empty());
    assert_eq!(state.undo[0].history_id, history_id);
    assert!(
        temp.path()
            .join("build/.cad-history/entries")
            .join(&history_id)
            .join("before/drawings/plan/entities.ndjson")
            .exists()
    );

    let undone = undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".to_owned(),
            expected_files: current_history_files(temp.path(), "plan").expect("files"),
        },
    )
    .expect("undo");
    assert_eq!(undone.operation, "undo");
    assert_eq!(fs::read(&path).expect("undone bytes"), before);
    let redone = redo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".to_owned(),
            expected_files: current_history_files(temp.path(), "plan").expect("files"),
        },
    )
    .expect("redo");
    assert_eq!(redone.operation, "redo");
    assert_eq!(fs::read(&path).expect("redone bytes"), current);
    assert_eq!(
        list_drawing_history(temp.path(), "plan")
            .expect("reloaded history")
            .undo
            .len(),
        1
    );
}

#[cfg(unix)]
#[test]
fn history_restore_preserves_permission_bits() {
    use std::os::unix::fs::PermissionsExt;

    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("mode");
    let result = apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    assert_eq!(
        fs::metadata(&path)
            .expect("metadata after edit")
            .permissions()
            .mode()
            & 0o777,
        0o640
    );
    undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".to_owned(),
            expected_files: current_history_files(temp.path(), "plan").expect("files"),
        },
    )
    .expect("undo");
    assert_eq!(
        fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
        0o640
    );
    assert!(result.history_id.is_some());
}

#[test]
fn stale_or_corrupt_history_never_changes_the_source() {
    let temp = test_project(false);
    let path = entities_path(temp.path(), "plan");
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    let current = fs::read(&path).expect("current");
    assert!(matches!(
        undo_drawing_edit(
            temp.path(),
            &DrawingHistoryRequest {
                drawing: "plan".to_owned(),
                expected_files: vec![HistoryFileRevision {
                    relative_path: "drawings/plan/entities.ndjson".to_owned(),
                    revision: "stale".to_owned(),
                    exists: true,
                }],
            },
        ),
        Err(EditError::RevisionConflict)
    ));
    assert_eq!(fs::read(&path).expect("unchanged"), current);

    let state = list_drawing_history(temp.path(), "plan").expect("state");
    let metadata_path = temp
        .path()
        .join("build/.cad-history/entries")
        .join(&state.undo[0].history_id)
        .join("metadata.json");
    fs::write(&metadata_path, b"not-json").expect("corrupt metadata");
    assert!(matches!(
        undo_drawing_edit(
            temp.path(),
            &DrawingHistoryRequest {
                drawing: "plan".to_owned(),
                expected_files: current_history_files(temp.path(), "plan").expect("files"),
            },
        ),
        Err(EditError::HistoryCorrupt(_))
    ));
    assert_eq!(fs::read(&path).expect("still unchanged"), current);
}

#[test]
fn history_publish_rejects_external_deletion_of_an_empty_file() {
    let temp = test_project(false);
    let path = temp.path().join("comments/plan.ndjson");
    fs::create_dir_all(path.parent().expect("comments parent")).expect("comments dir");
    fs::write(&path, b"").expect("empty comments file");
    let original = HistoryFileInput {
        relative_path: "comments/plan.ndjson".to_owned(),
        exists: true,
        bytes: Vec::new(),
        permissions: None,
    };
    let target = HistoryFileInput {
        relative_path: original.relative_path.clone(),
        exists: true,
        bytes: b"new\n".to_vec(),
        permissions: None,
    };
    fs::remove_file(&path).expect("external deletion");

    assert!(matches!(
        publish_history_file(temp.path(), &target, &original),
        Err(EditError::RevisionConflict)
    ));
    assert!(!path.exists());
}

#[test]
fn history_rollback_does_not_overwrite_an_external_change() {
    let temp = test_project(false);
    let path = temp.path().join("comments/plan.ndjson");
    fs::create_dir_all(path.parent().expect("comments parent")).expect("comments dir");
    let original = HistoryFileInput {
        relative_path: "comments/plan.ndjson".to_owned(),
        exists: true,
        bytes: b"original\n".to_vec(),
        permissions: None,
    };
    let published = HistoryFileInput {
        relative_path: original.relative_path.clone(),
        exists: true,
        bytes: b"published\n".to_vec(),
        permissions: None,
    };
    fs::write(&path, b"external\n").expect("external edit");

    restore_history_file_if_unchanged(temp.path(), &original, &published).expect("rollback check");
    assert_eq!(fs::read(&path).expect("external bytes"), b"external\n");
}

#[test]
fn new_edit_clears_redo_and_clear_history_removes_entries() {
    let temp = test_project(false);
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".to_owned(),
            expected_files: current_history_files(temp.path(), "plan").expect("files"),
        },
    )
    .expect("undo");
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [3.0, 0.0],
            duplicate: false,
        },
    );
    let state = list_drawing_history(temp.path(), "plan").expect("state");
    assert!(state.redo.is_empty());
    clear_drawing_history(temp.path(), "plan").expect("clear");
    let cleared = list_drawing_history(temp.path(), "plan").expect("cleared state");
    assert!(cleared.undo.is_empty());
    assert!(cleared.redo.is_empty());
}

#[test]
fn clear_history_holds_the_transaction_lock_and_next_edit_remains_undoable() {
    let temp = test_project(false);
    let operation = EditOperation::Translate {
        entity_id: "ent_01JZ0000000000000000000000".to_owned(),
        delta: [1., 0.],
        duplicate: false,
    };
    apply_test_edit(temp.path(), operation.clone());
    let before = fs::read(entities_path(temp.path(), "plan")).unwrap();
    clear_drawing_history_with(temp.path(), "plan", || {
        assert!(matches!(
            edit_lock().try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
    })
    .unwrap();
    let result = apply_test_edit(temp.path(), operation);
    let history = list_drawing_history(temp.path(), "plan").unwrap();
    assert_eq!(history.undo.len(), 1);
    assert_eq!(
        Some(&history.undo[0].history_id),
        result.history_id.as_ref()
    );
    undo_drawing_edit(
        temp.path(),
        &DrawingHistoryRequest {
            drawing: "plan".to_owned(),
            expected_files: history.current_files,
        },
    )
    .unwrap();
    assert_eq!(
        fs::read(entities_path(temp.path(), "plan")).unwrap(),
        before
    );
}

#[test]
fn clearing_a_drawing_keeps_project_scoped_history() {
    let temp = test_project(false);
    let other = temp.path().join("drawings/other");
    fs::create_dir_all(&other).expect("other drawing");
    fs::copy(
        temp.path().join("drawings/plan/layouts.toml"),
        other.join("layouts.toml"),
    )
    .expect("other layouts");
    fs::copy(
        temp.path().join("drawings/plan/entities.ndjson"),
        other.join("entities.ndjson"),
    )
    .expect("other entities");
    let before = read_history_file(temp.path(), "rules/layers.toml").expect("layers file");
    let mut stage = stage_history_transaction(
        temp.path(),
        "plan",
        "project",
        "layer.update",
        &[],
        std::slice::from_ref(&before),
    )
    .expect("stage project history");
    stage
        .prepare_after(std::slice::from_ref(&before))
        .expect("prepare project history");
    commit_history_stage(&mut stage).expect("commit project history");

    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    clear_drawing_history(temp.path(), "plan").expect("clear drawing history");

    let state = list_drawing_history(temp.path(), "plan").expect("history state");
    assert_eq!(state.undo.len(), 1);
    assert_eq!(state.undo[0].scope, "project");
    let other_state = list_drawing_history(temp.path(), "other").expect("other history state");
    assert_eq!(other_state.undo.len(), 1);
    assert_eq!(other_state.undo[0].scope, "project");
}

#[cfg(unix)]
#[test]
fn history_rejects_a_symlinked_build_directory() {
    use std::os::unix::fs::symlink;

    let temp = test_project(false);
    let outside = tempfile::tempdir().expect("outside dir");
    symlink(outside.path(), temp.path().join("build")).expect("build symlink");

    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: revision(
                &fs::read(entities_path(temp.path(), "plan")).expect("entities"),
            ),
            operation: EditOperation::Translate {
                entity_id: "ent_01JZ0000000000000000000000".to_owned(),
                delta: [1.0, 0.0],
                duplicate: false,
            },
        },
    );
    assert!(matches!(result, Err(EditError::HistoryUnavailable(_))));
    assert!(!outside.path().join(".cad-history").exists());
}

#[cfg(unix)]
#[test]
fn history_rejects_a_symlinked_entries_directory() {
    use std::os::unix::fs::symlink;

    let temp = test_project(false);
    let outside = tempfile::tempdir().expect("outside dir");
    fs::create_dir_all(temp.path().join("build/.cad-history")).expect("history root");
    symlink(
        outside.path(),
        temp.path().join("build/.cad-history/entries"),
    )
    .expect("entries symlink");

    let result = apply_edit(
        temp.path(),
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision: revision(
                &fs::read(entities_path(temp.path(), "plan")).expect("entities"),
            ),
            operation: EditOperation::Translate {
                entity_id: "ent_01JZ0000000000000000000000".to_owned(),
                delta: [1.0, 0.0],
                duplicate: false,
            },
        },
    );
    assert!(matches!(result, Err(EditError::HistoryUnavailable(_))));
    assert!(
        fs::read_dir(outside.path())
            .expect("outside")
            .next()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn history_apis_reject_symlinked_canonical_sources_without_touching_the_target() {
    use std::os::unix::fs::symlink;

    let temp = test_project(false);
    apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    let entities = entities_path(temp.path(), "plan");
    let external = tempfile::NamedTempFile::new().expect("external target");
    fs::write(external.path(), b"external must survive\n").expect("external bytes");
    fs::remove_file(&entities).expect("remove canonical source");
    symlink(external.path(), &entities).expect("source symlink");

    assert!(matches!(
        list_drawing_history(temp.path(), "plan"),
        Err(EditError::InvalidEntity(_))
    ));
    assert!(matches!(
        undo_drawing_edit(
            temp.path(),
            &DrawingHistoryRequest {
                drawing: "plan".to_owned(),
                expected_files: Vec::new(),
            },
        ),
        Err(EditError::InvalidEntity(_))
    ));
    assert_eq!(
        fs::read(external.path()).expect("external bytes"),
        b"external must survive\n"
    );
}

#[test]
fn history_prunes_the_oldest_entry_at_the_limit() {
    let temp = test_project(false);
    let root = temp.path().join("build/.cad-history");
    let ids = (0..HISTORY_LIMIT)
        .map(|i| format!("fixture_{i}"))
        .collect::<Vec<_>>();
    for id in &ids {
        fs::create_dir_all(root.join("entries").join(id)).unwrap();
    }
    write_history_index(
        &root,
        &HistoryIndex {
            undo: ids.clone(),
            redo: Vec::new(),
            limit: HISTORY_LIMIT,
        },
    )
    .unwrap();
    let result = apply_test_edit(
        temp.path(),
        EditOperation::Translate {
            entity_id: "ent_01JZ0000000000000000000000".to_owned(),
            delta: [1.0, 0.0],
            duplicate: false,
        },
    );
    let index = read_history_index(&root).unwrap();
    assert_eq!(index.undo.len(), HISTORY_LIMIT);
    assert_eq!(&index.undo[..HISTORY_LIMIT - 1], &ids[1..]);
    assert_eq!(index.undo.last(), result.history_id.as_ref());
    assert!(index.redo.is_empty());
    assert!(!root.join("entries").join(&ids[0]).exists());
    assert!(
        root.join("entries")
            .join(index.undo.last().unwrap())
            .exists()
    );
}

fn entity_point(entity: &Entity, key: &str) -> Point {
    let value = serde_json::to_value(entity).expect("entity json");
    value[key]
        .as_array()
        .expect("point")
        .iter()
        .map(|value| value.as_f64().expect("number"))
        .collect::<Vec<_>>()
        .try_into()
        .expect("two coordinates")
}

fn apply_test_edit(project_path: &Path, operation: EditOperation) -> DrawingEditResult {
    let project = cad_model::load_project(project_path).expect("project");
    let state = editor_state(&project, "plan").expect("editor state");
    let expected_revision = match &operation {
        EditOperation::UpdateLayout { .. } => {
            layout_revision(project_path, "plan").expect("layout revision")
        }
        EditOperation::UpdateBlockDefinition { block, .. } => {
            block_definition_revision(project_path, block).expect("block revision")
        }
        _ => state.revision,
    };
    apply_edit(
        project_path,
        &DrawingEditRequest {
            drawing: "plan".to_owned(),
            expected_revision,
            operation,
        },
    )
    .expect("edit")
}

fn test_project(locked: bool) -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(temp.path().join("rules")).expect("rules");
    fs::create_dir_all(temp.path().join("drawings/plan")).expect("drawing");
    fs::write(
        temp.path().join("cad.project.toml"),
        "schema_version = \"0.3\"\nname = \"edit-test\"\n",
    )
    .expect("project");
    fs::write(
        temp.path().join("rules/layers.toml"),
        format!("active_layer = \"0-1\"\n\n[layers.\"0-1\"]\nname = \"Edit\"\nvisible = true\nlocked = {locked}\nprintable = true\ncolor = \"black\"\nline_type = \"solid\"\nline_width = 0.25\n"),
    )
    .expect("layers");
    fs::write(
        temp.path().join("rules/styles.toml"),
        "[colors.black]\nrgb = \"#000000\"\nprint_width = 0.25\n\n[line_types.solid]\ndash = []\n\n[pens]\n\n[text_styles]\n\n[dimension_styles]\n",
    )
    .expect("styles");
    fs::write(
        temp.path().join("drawings/plan/layouts.toml"),
        "schema_version = \"0.3\"\nactive_layout = \"default\"\n\n[layouts.default]\nname = \"default\"\npaper = \"A3\"\norientation = \"landscape\"\nscale = \"1/1\"\norigin = [0.0, 0.0]\nmargins = [0.0, 0.0, 0.0, 0.0]\n",
    )
    .expect("layouts");
    fs::write(
        entities_path(temp.path(), "plan"),
        concat!(
            "{\"schema_version\":\"0.3\",\"id\":\"ent_01JZ0000000000000000000000\",\"type\":\"line\",\"layer\":\"0-1\",\"p1\":[0.0,0.0],\"p2\":[10.0,0.0]}\n",
            "{ \"schema_version\": \"0.3\", \"id\": \"ent_01JZ0000000000000000000001\",  \"type\": \"line\", \"layer\": \"0-1\", \"p1\": [5.0,-5.0], \"p2\": [5.0,5.0] }\n"
        ),
    )
    .expect("entities");
    temp
}
