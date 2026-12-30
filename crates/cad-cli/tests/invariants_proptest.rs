//! Property-based tests for historical bug fixes and formal system invariants.

use cad_diff::{ChangeKind, diff_projects};
use cad_edit::{
    DrawingEditRequest, DrawingHistoryRequest, EditOperation, ProjectTemplateRequest, apply_edit,
    create_project, editor_state, redo_drawing_edit, undo_drawing_edit,
};
use cad_model::{
    DimensionAnchor, DimensionFeature, DimensionMeasurement, Entity, SheetOrientation,
    dimension_offset_segment, ellipse_bbox, ellipse_point, entity_bbox, evaluate_dimension,
    load_project,
};
use proptest::prelude::*;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn make_temp_project(
    temp: &tempfile::TempDir,
    folder: &str,
    entities_ndjson: &str,
) -> std::path::PathBuf {
    let created = create_project(&ProjectTemplateRequest {
        parent_dir: temp.path().display().to_string(),
        folder_name: folder.to_owned(),
        project_name: folder.to_owned(),
        drawing: "plan".to_owned(),
        paper: "A3".to_owned(),
        orientation: SheetOrientation::Landscape,
        scale_denominator: 100,
    })
    .expect("project template");
    let root = std::path::PathBuf::from(created.project_path);
    fs::write(root.join("drawings/plan/entities.ndjson"), entities_ndjson).expect("write entities");
    root
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(48)
    })]

    /// Historical bug `a4f2438` + Counterexample 4:
    /// Tight bounding box soundness, optimality, and sweep-reversal symmetry for rotated
    /// elliptical/circular arcs (including shallow large-radius sweeps), sector/ring CurveSolids,
    /// and offset Dimensions.
    #[test]
    fn prop_arc_ellipse_curve_solid_and_dimension_bboxes_are_sound_and_tight(
        cx in -50_000.0_f64..50_000.0,
        cy in -50_000.0_f64..50_000.0,
        rx in 1.0_f64..1_000_000.0,
        aspect in 0.1_f64..2.0,
        rot_deg in -180.0_f64..180.0,
        start_deg in -360.0_f64..360.0,
        sweep_deg in prop_oneof![-359.9_f64..-0.001, 0.001_f64..359.9, Just(360.0)],
        solid_ratio in 0.0_f64..0.95,
        use_ring in any::<bool>(),
        dim_dx in 10.0_f64..5000.0,
        dim_dy in -5000.0_f64..5000.0,
        dim_offset in -1000.0_f64..1000.0,
    ) {
        let ry = (rx * aspect).max(1.0);
        let end_deg = start_deg + sweep_deg;
        let bbox = ellipse_bbox([cx, cy], rx, ry, rot_deg, start_deg, end_deg)
            .expect("valid ellipse sweep must have bbox");
        let reversed = ellipse_bbox([cx, cy], rx, ry, rot_deg, end_deg, start_deg)
            .expect("reversed sweep must have bbox");

        // Reversal symmetry invariant
        let tol = 1e-6 * rx.max(ry).max(1.0);
        prop_assert!((bbox.min[0] - reversed.min[0]).abs() <= tol);
        prop_assert!((bbox.min[1] - reversed.min[1]).abs() <= tol);
        prop_assert!((bbox.max[0] - reversed.max[0]).abs() <= tol);
        prop_assert!((bbox.max[1] - reversed.max[1]).abs() <= tol);

        // Containment soundness across dense samples + tightness check
        let mut sample_min = [f64::INFINITY; 2];
        let mut sample_max = [f64::NEG_INFINITY; 2];
        let steps = 256_usize;
        for i in 0..=steps {
            let angle = start_deg + sweep_deg * (i as f64 / steps as f64);
            let p = ellipse_point([cx, cy], rx, ry, rot_deg, angle);
            prop_assert!(p[0] >= bbox.min[0] - tol && p[0] <= bbox.max[0] + tol);
            prop_assert!(p[1] >= bbox.min[1] - tol && p[1] <= bbox.max[1] + tol);
            sample_min[0] = sample_min[0].min(p[0]);
            sample_min[1] = sample_min[1].min(p[1]);
            sample_max[0] = sample_max[0].max(p[0]);
            sample_max[1] = sample_max[1].max(p[1]);
        }
        // Tightness: analytic extremum cannot lie outside dense sample envelope by more than step chord error
        let chord_tol = rx.max(ry) * (sweep_deg.abs().to_radians() / steps as f64).powi(2) + tol;
        prop_assert!((sample_min[0] - bbox.min[0]).abs() <= chord_tol);
        prop_assert!((sample_max[0] - bbox.max[0]).abs() <= chord_tol);
        prop_assert!((sample_min[1] - bbox.min[1]).abs() <= chord_tol);
        prop_assert!((sample_max[1] - bbox.max[1]).abs() <= chord_tol);

        // Counterexample 4a: CurveSolid sector apex or inner ring arc containment
        let solid_param = if use_ring { rx * solid_ratio.max(0.05) } else { 0.0 };
        let csolid: Entity = serde_json::from_value(serde_json::json!({
            "schema_version": "0.3",
            "id": "ent_01JZ0000000000000000000201",
            "type": "curve_solid",
            "layer": "0-1",
            "center": [cx, cy],
            "radius": rx,
            "flatness": ry / rx,
            "rotation_deg": rot_deg,
            "start_deg": start_deg,
            "end_deg": end_deg,
            "solid_param": solid_param,
            "encoding_code": 101,
            "fill": "jw_black"
        }))
        .unwrap();
        let cs_bbox = entity_bbox(&csolid).expect("curve_solid bbox");
        if sweep_deg.abs() < 360.0 - 1e-9 && !use_ring {
            prop_assert!(cx >= cs_bbox.min[0] - tol && cx <= cs_bbox.max[0] + tol);
            prop_assert!(cy >= cs_bbox.min[1] - tol && cy <= cs_bbox.max[1] + tol);
        } else if sweep_deg.abs() < 360.0 - 1e-9 && use_ring {
            for angle in [start_deg, start_deg + sweep_deg * 0.5, end_deg] {
                let inner_pt = ellipse_point([cx, cy], solid_param, ry * (solid_param / rx), rot_deg, angle);
                prop_assert!(inner_pt[0] >= cs_bbox.min[0] - tol && inner_pt[0] <= cs_bbox.max[0] + tol);
                prop_assert!(inner_pt[1] >= cs_bbox.min[1] - tol && inner_pt[1] <= cs_bbox.max[1] + tol);
            }
        }

        // Counterexample 4b: Dimension offset segment containment
        let p1 = [cx, cy];
        let p2 = [cx + dim_dx, cy + dim_dy];
        let dim: Entity = serde_json::from_value(serde_json::json!({
            "schema_version": "0.3",
            "id": "ent_01JZ0000000000000000000202",
            "type": "dimension",
            "layer": "0-1",
            "style": "dim_100",
            "p1": p1,
            "p2": p2,
            "offset": dim_offset,
            "value": null
        }))
        .unwrap();
        let d_bbox = entity_bbox(&dim).expect("dimension bbox");
        let (d1, d2) = dimension_offset_segment(p1, p2, dim_offset).unwrap();
        for pt in [p1, p2, d1, d2] {
            prop_assert!(pt[0] >= d_bbox.min[0] - 1e-6 && pt[0] <= d_bbox.max[0] + 1e-6);
            prop_assert!(pt[1] >= d_bbox.min[1] - 1e-6 && pt[1] <= d_bbox.max[1] + 1e-6);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(24)
    })]

    /// Historical bugs `703ac45` & `ede6c72`:
    /// Transactional edits preserve associated dimension anchors, scale measured values accurately,
    /// fail closed on stale revisions, and Undo/Redo restores byte-exact source contents and newlines.
    #[test]
    fn prop_transactional_edits_preserve_associated_dimensions_and_byte_exact_undo_redo(
        x1 in -5000.0_f64..5000.0,
        y1 in -5000.0_f64..5000.0,
        span_x in 100.0_f64..4000.0,
        span_y in 100.0_f64..4000.0,
        dx in -2000.0_f64..2000.0,
        dy in -2000.0_f64..2000.0,
        scale_factor in 0.25_f64..4.0,
        use_crlf in any::<bool>(),
    ) {
        let temp = tempfile::tempdir().unwrap();
        let line_id = "ent_01JZ0000000000000000000301";
        let circle_id = "ent_01JZ0000000000000000000302";
        let hdim_id = "ent_01JZ0000000000000000000303";
        let rdim_id = "ent_01JZ0000000000000000000304";
        let nl = if use_crlf { "\r\n" } else { "\n" };

        let line = serde_json::json!({
            "schema_version": "0.3", "id": line_id, "type": "line", "layer": "0-1",
            "p1": [x1, y1], "p2": [x1 + span_x, y1 + span_y]
        });
        let circle = serde_json::json!({
            "schema_version": "0.3", "id": circle_id, "type": "circle", "layer": "0-1",
            "center": [x1, y1], "radius": span_x * 0.5
        });
        let hdim = serde_json::json!({
            "schema_version": "0.3", "id": hdim_id, "type": "dimension", "layer": "0-1",
            "style": "standard", "p1": [0.0, 0.0], "p2": [100.0, 0.0], "offset": 150.0, "value": null,
            "measurement": {
                "kind": "aligned",
                "first": {"kind": "entity", "entity_id": line_id, "feature": "start"},
                "second": {"kind": "entity", "entity_id": line_id, "feature": "midpoint"}
            }
        });
        let rdim = serde_json::json!({
            "schema_version": "0.3", "id": rdim_id, "type": "dimension", "layer": "0-1",
            "style": "standard", "p1": [0.0, 0.0], "p2": [100.0, 0.0], "offset": 100.0, "value": null,
            "measurement": {
                "kind": "radius",
                "center": {"kind": "entity", "entity_id": circle_id, "feature": "center"},
                "rim": {"kind": "entity", "entity_id": circle_id, "feature": "quadrant", "index": 1}
            }
        });

        let initial_ndjson = format!("{line}{nl}{circle}{nl}{hdim}{nl}{rdim}{nl}");
        let root = make_temp_project(&temp, "edit_prop", &initial_ndjson);
        let entities_file = root.join("drawings/plan/entities.ndjson");
        let original_bytes = fs::read(&entities_file).unwrap();

        let source0 = load_project(&root).unwrap();
        let orig_half_len = (span_x.hypot(span_y)) * 0.5;
        let orig_radius = span_x * 0.5;
        let eval_h0 = evaluate_dimension(&source0, &source0.drawings[0].entities[2].entity).unwrap();
        let eval_r0 = evaluate_dimension(&source0, &source0.drawings[0].entities[3].entity).unwrap();
        prop_assert!((eval_h0.measured - orig_half_len).abs() < 1e-6);
        prop_assert!((eval_r0.measured - orig_radius).abs() < 1e-6);

        // Stale revision must fail closed without touching bytes on disk
        let stale = apply_edit(
            &root,
            &DrawingEditRequest {
                drawing: "plan".into(),
                expected_revision: "0000000000000000000000000000000000000000000000000000000000000000".into(),
                operation: EditOperation::TranslateMany {
                    entity_ids: vec![line_id.into(), circle_id.into()],
                    delta: [dx, dy],
                    duplicate: false,
                },
            },
        );
        prop_assert!(stale.is_err());
        prop_assert_eq!(fs::read(&entities_file).unwrap(), original_bytes.clone());

        // Apply uniform scale to geometry; associated dimensions must follow automatically
        let rev0 = editor_state(&source0, "plan").unwrap().revision;
        let scaled = apply_edit(
            &root,
            &DrawingEditRequest {
                drawing: "plan".into(),
                expected_revision: rev0,
                operation: EditOperation::Scale {
                    entity_ids: vec![line_id.into(), circle_id.into(), hdim_id.into(), rdim_id.into()],
                    center: [x1, y1],
                    factor: scale_factor,
                },
            },
        )
        .unwrap();
        let scaled_bytes = fs::read(&entities_file).unwrap();
        prop_assert_ne!(&scaled_bytes, &original_bytes);
        let source1 = load_project(&root).unwrap();
        prop_assert!(cad_check::check_loaded_project(&source1).is_ok());

        let eval_h1 = evaluate_dimension(&source1, &source1.drawings[0].entities[2].entity).unwrap();
        let eval_r1 = evaluate_dimension(&source1, &source1.drawings[0].entities[3].entity).unwrap();
        prop_assert!((eval_h1.measured - orig_half_len * scale_factor).abs() < 1e-4);
        prop_assert!((eval_r1.measured - orig_radius * scale_factor).abs() < 1e-4);

        // Undo must restore exact original bytes (including CRLF/LF); Redo must restore exact scaled bytes
        let _ = scaled;
        let hist_req = DrawingHistoryRequest {
            drawing: "plan".into(),
            expected_files: Vec::new(),
        };
        undo_drawing_edit(&root, &hist_req).unwrap();
        prop_assert_eq!(fs::read(&entities_file).unwrap(), original_bytes);
        redo_drawing_edit(&root, &hist_req).unwrap();
        prop_assert_eq!(fs::read(&entities_file).unwrap(), scaled_bytes);
    }

    /// Formal system invariants:
    /// 1. Checker Soundness: `check_loaded_project(P).is_ok()` => `render_drawing_svg`,
    ///    `render_drawing_pdf` execute without error.
    /// 2. Semantic Diff Reflexivity (`diff(P, P)` has zero entity changes) and Symmetry
    ///    (`Added(P, Q) == Removed(Q, P)` and `Modified(P, Q) == Modified(Q, P)`).
    /// 3. Clipboard 90-degree rotation swaps Horizontal/Vertical associated dimension axes and
    ///    preserves scaled measured lengths in destination projects.
    #[test]
    fn prop_checker_soundness_diff_algebra_and_clipboard_rotation_invariants(
        w in 200.0_f64..3000.0,
        h in 200.0_f64..3000.0,
        delta in 50.0_f64..500.0,
        quarter_turns in 0_i32..4,
        paste_scale in 0.5_f64..2.5,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let wall_id = "ent_01JZ0000000000000000000401";
        let hdim_id = "ent_01JZ0000000000000000000402";
        let text_id = "ent_01JZ0000000000000000000403";

        let build_ndjson = |width: f64, include_extra: bool| -> String {
            let mut rows = vec![
                serde_json::json!({
                    "schema_version": "0.3", "id": wall_id, "type": "polyline", "layer": "0-1",
                    "points": [[0.0, 0.0], [width, 0.0], [width, h], [0.0, h], [0.0, 0.0]],
                    "closed": true
                }).to_string(),
                serde_json::json!({
                    "schema_version": "0.3", "id": hdim_id, "type": "dimension", "layer": "0-1",
                    "style": "standard", "p1": [0.0, 0.0], "p2": [w, 0.0], "offset": 200.0,
                    "value": null,
                    "measurement": {
                        "kind": "horizontal",
                        "first": {"kind": "entity", "entity_id": wall_id, "feature": "vertex", "index": 0},
                        "second": {"kind": "entity", "entity_id": wall_id, "feature": "vertex", "index": 1}
                    }
                }).to_string(),
                serde_json::json!({
                    "schema_version": "0.3", "id": text_id, "type": "text", "layer": "0-1",
                    "style": "standard", "at": [100.0, 100.0], "rotation_deg": 0.0,
                    "writing_mode": "vertical_upright", "value": "洋室\nA1"
                }).to_string(),
            ];
            if include_extra {
                rows.push(serde_json::json!({
                    "schema_version": "0.3", "id": "ent_01JZ0000000000000000000404",
                    "type": "circle", "layer": "0-1", "center": [500.0, 500.0], "radius": 120.0
                }).to_string());
            }
            rows.join("\n") + "\n"
        };

        let root_p = make_temp_project(&temp, "proj_p", &build_ndjson(w, false));
        let root_q = make_temp_project(&temp, "proj_q", &build_ndjson(w + delta, true));
        let proj_p = load_project(&root_p).unwrap();
        let proj_q = load_project(&root_q).unwrap();

        prop_assert!(cad_check::check_loaded_project(&proj_p).is_ok());
        prop_assert!(cad_check::check_loaded_project(&proj_q).is_ok());

        // Checker soundness => total SVG and PDF rendering
        prop_assert!(cad_render_svg::render_drawing_svg(&proj_p, "plan").is_ok());
        prop_assert!(cad_render_pdf::render_drawing_pdf(&proj_p, "plan", None).is_ok());

        // Semantic diff reflexivity: diff(P, P) has zero non-unchanged entity deltas
        let self_diff = diff_projects(&proj_p, &proj_p);
        prop_assert!(
            self_diff.changes.iter().all(|c| c.kind == ChangeKind::Unchanged),
            "reflexive diff had changes: {:?}",
            self_diff.changes
        );

        // Semantic diff symmetry: Added(P,Q) == Removed(Q,P), Modified(P,Q) == Modified(Q,P)
        let pq = diff_projects(&proj_p, &proj_q);
        let qp = diff_projects(&proj_q, &proj_p);
        let by_kind = |rep: &cad_diff::DiffReport, kind: ChangeKind| -> BTreeSet<String> {
            rep.changes
                .iter()
                .filter(|c| c.kind == kind)
                .map(|c| c.entity_id.clone())
                .collect()
        };
        prop_assert_eq!(by_kind(&pq, ChangeKind::Added), by_kind(&qp, ChangeKind::Removed));
        prop_assert_eq!(by_kind(&pq, ChangeKind::Removed), by_kind(&qp, ChangeKind::Added));
        prop_assert_eq!(by_kind(&pq, ChangeKind::Modified), by_kind(&qp, ChangeKind::Modified));
        // Dependency propagation: moving wall width while keeping hdim_id's record
        // byte-identical must mark hdim_id Modified with DependencyChanged!
        prop_assert!(by_kind(&pq, ChangeKind::Modified).contains(hdim_id));
        let hdim_change = pq
            .changes
            .iter()
            .find(|c| c.entity_id == hdim_id)
            .expect("hdim_id change entry");
        prop_assert!(
            hdim_change
                .reasons
                .contains(&cad_diff::ChangeReason::DependencyChanged),
            "expected DependencyChanged on unchanged associated dimension, got: {:?}",
            hdim_change.reasons
        );

        // Clipboard copy + rotated/scaled paste into a destination project
        let clip = cad_toolkit::clipboard::capture(
            &root_p,
            "plan",
            &[wall_id.to_owned(), hdim_id.to_owned()],
            [0.0, 0.0],
            cad_toolkit::clipboard::DimensionCopyPolicy::IncludeReferences,
        )
        .unwrap();
        let dest_root = make_temp_project(&temp, "proj_dest", "");
        let rot = f64::from(quarter_turns * 90);
        let mut plan = cad_toolkit::clipboard::plan(
            &dest_root,
            &clip,
            &cad_toolkit::clipboard::PasteRequest {
                drawing: "plan".into(),
                at: [1000.0, 2000.0],
                rotation_deg: rot,
                scale: paste_scale,
            },
        )
        .unwrap();
        let hash = plan.report.plan_hash.clone();
        cad_toolkit::clipboard::apply(&mut plan, &hash).unwrap();

        let dest_loaded = load_project(&dest_root).unwrap();
        prop_assert!(cad_check::check_loaded_project(&dest_loaded).is_ok());
        let pasted_dim = dest_loaded.drawings[0]
            .entities
            .iter()
            .find_map(|r| match &r.entity {
                Entity::Dimension { measurement: Some(m), .. } => Some((&r.entity, m.as_ref())),
                _ => None,
            })
            .expect("pasted associated dimension");
        let is_horiz = matches!(pasted_dim.1, DimensionMeasurement::Horizontal { .. });
        let is_vert = matches!(pasted_dim.1, DimensionMeasurement::Vertical { .. });
        if quarter_turns % 2 == 0 {
            prop_assert!(is_horiz);
        } else {
            prop_assert!(is_vert);
        }
        let evaluated = evaluate_dimension(&dest_loaded, pasted_dim.0).unwrap();
        prop_assert!((evaluated.measured - w * paste_scale).abs() < 1e-4);
        let _ = (Path::new(""), DimensionAnchor::Fixed { point: [0.0, 0.0] }, DimensionFeature::Start);
    }
}
