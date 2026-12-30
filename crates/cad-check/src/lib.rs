//! Strict CAD checker crate.
//!
//! This crate validates parsed CAD source and emits the structured JSON
//! diagnostics consumed by the CLI and later viewer phases.

use cad_model::{Entity, EntityRecord, ModelError, ProjectSource, entity_bbox};
use encoding_rs::SHIFT_JIS;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub const CHECK_SCHEMA_VERSION: &str = cad_model::CURRENT_SCHEMA_VERSION;
const EPSILON_MM: f64 = 0.001;
// Angular sweeps have their own units; a small angle can describe a long arc.
const EPSILON_DEG: f64 = 1e-9;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CheckTarget {
    #[default]
    Cad,
    JwwV600,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckDiagnostic {
    pub severity: Severity,
    pub file: String,
    pub line: Option<usize>,
    pub entity_id: Option<String>,
    pub field: Option<String>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckReport {
    pub schema_version: String,
    pub status: CheckStatus,
    pub diagnostics: Vec<CheckDiagnostic>,
}

impl CheckReport {
    #[must_use]
    pub fn new(diagnostics: Vec<CheckDiagnostic>) -> Self {
        let status = if diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
        {
            CheckStatus::Error
        } else {
            CheckStatus::Ok
        };
        Self {
            schema_version: CHECK_SCHEMA_VERSION.to_owned(),
            status,
            diagnostics,
        }
    }

    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.status == CheckStatus::Ok
    }
}

pub fn check_project(root: impl AsRef<Path>) -> CheckReport {
    let root = root.as_ref();
    match cad_model::load_project(root) {
        Ok(project) => check_loaded_project(&project),
        Err(error) => CheckReport::new(vec![model_error_to_diagnostic(root, &error)]),
    }
}

pub fn check_project_for_target(
    root: impl AsRef<Path>,
    target: CheckTarget,
    drawing_name: Option<&str>,
) -> CheckReport {
    let root = root.as_ref();
    match cad_model::load_project(root) {
        Ok(project) => {
            let mut effective_target = target;
            let mut effective_drawing = drawing_name.map(str::to_owned);
            let mut preservation_diagnostics = Vec::new();
            if target == CheckTarget::JwwV600 {
                match cad_model::verified_jww_preservation_snapshot(root) {
                    Ok(Some(snapshot)) => {
                        effective_drawing
                            .get_or_insert_with(|| snapshot.manifest.drawing_name.clone());
                        if !project
                            .drawings
                            .iter()
                            .any(|drawing| drawing.name == snapshot.manifest.drawing_name)
                        {
                            preservation_diagnostics.push(CheckDiagnostic {
                                severity: Severity::Error,
                                file: "drawings".to_owned(),
                                line: None,
                                entity_id: None,
                                field: None,
                                code: "jww.drawing_not_found".to_owned(),
                                message: format!(
                                    "preserved drawing {:?} was not found",
                                    snapshot.manifest.drawing_name
                                ),
                            });
                        }
                        if effective_drawing.as_deref()
                            != Some(snapshot.manifest.drawing_name.as_str())
                        {
                            preservation_diagnostics.push(CheckDiagnostic {
                                severity: Severity::Error,
                                file: "drawings".to_owned(),
                                line: None,
                                entity_id: None,
                                field: None,
                                code: "jww.preservation_drawing_mismatch".to_owned(),
                                message: format!(
                                    "preserved JWW drawing is {:?}, not {:?}",
                                    snapshot.manifest.drawing_name,
                                    effective_drawing.as_deref().unwrap_or_default()
                                ),
                            });
                        }
                        match cad_model::jww_relevant_source_manifest(root) {
                            Ok(current) if current == snapshot.manifest.source_revisions => {
                                effective_target = CheckTarget::Cad;
                            }
                            Ok(_)
                                if snapshot.manifest.edit_capability
                                    == cad_model::JwwEditCapability::ExactOnly =>
                            {
                                preservation_diagnostics.push(CheckDiagnostic {
                                    severity: Severity::Error,
                                    file: cad_model::JWW_PRESERVATION_RELATIVE_PATH.to_owned(),
                                    line: None,
                                    entity_id: None,
                                    field: None,
                                    code: "jww.exact_only_source_changed".to_owned(),
                                    message: "this JWW import has no safe record mapping; edited source cannot be exported"
                                        .to_owned(),
                                });
                            }
                            Ok(_) => {}
                            Err(error) => preservation_diagnostics
                                .push(model_error_to_diagnostic(root, &error)),
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        preservation_diagnostics.push(model_error_to_diagnostic(root, &error));
                        effective_target = CheckTarget::Cad;
                    }
                }
            }
            let mut diagnostics = check_loaded_project_for_target(
                &project,
                effective_target,
                effective_drawing.as_deref(),
            )
            .diagnostics;
            diagnostics.extend(preservation_diagnostics);
            CheckReport::new(diagnostics)
        }
        Err(error) => CheckReport::new(vec![model_error_to_diagnostic(root, &error)]),
    }
}

#[must_use]
pub fn check_loaded_project(project: &ProjectSource) -> CheckReport {
    let entity_index = cad_model::ProjectEntityIndex::new(project);
    let mut checker = Checker::new(project, &entity_index);
    checker.check();
    CheckReport::new(checker.diagnostics)
}

#[must_use]
pub fn check_loaded_project_for_target(
    project: &ProjectSource,
    target: CheckTarget,
    drawing_name: Option<&str>,
) -> CheckReport {
    let mut diagnostics = check_loaded_project(project).diagnostics;
    if target == CheckTarget::JwwV600 {
        diagnostics.extend(jww_v600_diagnostics(project, drawing_name));
    }
    CheckReport::new(diagnostics)
}

fn jww_v600_diagnostics(
    project: &ProjectSource,
    drawing_name: Option<&str>,
) -> Vec<CheckDiagnostic> {
    let mut diagnostics = Vec::new();
    check_cp932_metadata(
        &mut diagnostics,
        "cad.project.toml",
        "name",
        &project.project.name,
    );
    for (group_id, group) in &project.layers.groups {
        check_cp932_metadata(
            &mut diagnostics,
            "rules/layers.toml",
            &format!("groups.{group_id}.name"),
            &group.name,
        );
    }
    for (layer_id, layer) in &project.layers.layers {
        check_cp932_metadata(
            &mut diagnostics,
            "rules/layers.toml",
            &format!("layers.{layer_id}.name"),
            &layer.name,
        );
    }
    for (block_id, block) in &project.blocks {
        check_cp932_metadata(
            &mut diagnostics,
            &format!("blocks/{block_id}/definition.toml"),
            "name",
            &block.config.name,
        );
    }
    let drawing = drawing_name
        .and_then(|name| project.drawings.iter().find(|drawing| drawing.name == name))
        .or_else(|| (project.drawings.len() == 1).then(|| &project.drawings[0]));
    let Some(drawing) = drawing else {
        diagnostics.push(CheckDiagnostic {
            severity: Severity::Error,
            file: "drawings".to_owned(),
            line: None,
            entity_id: None,
            field: None,
            code: if drawing_name.is_some() {
                "jww.drawing_not_found"
            } else {
                "jww.drawing_required"
            }
            .to_owned(),
            message: drawing_name.map_or_else(
                || "--drawing is required when a project contains multiple drawings".to_owned(),
                |name| format!("drawing {name:?} was not found"),
            ),
        });
        return diagnostics;
    };
    if drawing
        .layouts
        .active()
        .is_some_and(|layout| !layout.viewports.is_empty())
    {
        push_jww_diagnostic(&mut diagnostics,Severity::Error,&format!("drawings/{}/layouts.toml",drawing.name),None,Some("layouts.active.viewports".into()),"jww.sheet_viewports_unsupported","Sheet viewport clipping and placement have no validated JWW mapping; export SVG/PDF or select a model layout".into());
    }

    if project.layers.groups.len() > 16 {
        push_jww_diagnostic(
            &mut diagnostics,
            Severity::Error,
            "rules/layers.toml",
            None,
            None,
            "jww.layer_group_limit",
            "JWW v600 supports at most 16 layer groups".to_owned(),
        );
    }
    for group_id in project.layers.groups.keys() {
        let count = project
            .layers
            .layers
            .values()
            .filter(|layer| layer.group.as_deref() == Some(group_id))
            .count();
        if count > 16 {
            push_jww_diagnostic(
                &mut diagnostics,
                Severity::Error,
                "rules/layers.toml",
                None,
                Some(format!("groups.{group_id}")),
                "jww.layer_limit",
                format!("layer group {group_id:?} contains {count} layers; JWW v600 supports 16"),
            );
        }
    }
    if drawing
        .layouts
        .active()
        .is_some_and(|layout| matches!(layout.orientation, cad_model::SheetOrientation::Landscape))
    {
        push_jww_diagnostic(
            &mut diagnostics,
            Severity::Warning,
            &format!("drawings/{}/layouts.toml", drawing.name),
            None,
            Some("layouts.active.orientation".to_owned()),
            "jww.layout_orientation_approximated",
            "JWW v600 has no independent layout orientation flag".to_owned(),
        );
    }

    let file = format!("drawings/{}/entities.ndjson", drawing.name);
    let top_level_records = drawing
        .entities
        .iter()
        .map(|record| jww_record_count(&record.entity))
        .sum::<usize>();
    if top_level_records > 65_534 {
        push_jww_diagnostic(
            &mut diagnostics,
            Severity::Error,
            &file,
            None,
            None,
            "jww.record_limit",
            format!(
                "best-effort expansion produces {top_level_records} records; JWW v600 supports 65534"
            ),
        );
    }
    for (block_id, block) in &project.blocks {
        let count = block
            .entities
            .iter()
            .map(|record| jww_record_count(&record.entity))
            .sum::<usize>();
        if count > 65_534 {
            push_jww_diagnostic(
                &mut diagnostics,
                Severity::Error,
                &format!("blocks/{block_id}/entities.ndjson"),
                None,
                None,
                "jww.block_record_limit",
                format!("block expansion produces {count} records; JWW v600 supports 65534"),
            );
        }
    }
    for record in &drawing.entities {
        check_jww_entity(&mut diagnostics, project, &file, record);
    }
    for (block_id, block) in &project.blocks {
        let file = format!("blocks/{block_id}/entities.ndjson");
        for record in &block.entities {
            check_jww_entity(&mut diagnostics, project, &file, record);
        }
    }
    diagnostics
}

fn check_jww_entity(
    diagnostics: &mut Vec<CheckDiagnostic>,
    project: &ProjectSource,
    file: &str,
    record: &EntityRecord,
) {
    check_jww_entity_style(diagnostics, project, file, record);
    match &record.entity {
        Entity::Polyline { .. } => push_jww_entity_warning(
            diagnostics,
            file,
            record,
            "jww.polyline_expanded",
            "polyline is exported as individual JWW line records",
        ),
        Entity::Hatch { pattern, loops, .. } => {
            if pattern == "solid" {
                if loops.len() > 1 {
                    push_jww_entity_warning(
                        diagnostics,
                        file,
                        record,
                        "jww.hatch_loops_approximated",
                        "multiple hatch loops are emitted as independent solid polygons",
                    );
                }
            } else if matches!(pattern.as_str(), "parallel" | "cross") {
                push_jww_entity_warning(
                    diagnostics,
                    file,
                    record,
                    "jww.hatch_pattern_expanded",
                    "hatch pattern is expanded to even-odd clipped JWW lines",
                );
            }
        }
        Entity::Dimension {
            value,
            style,
            measurement,
            text_mirror_y,
            ..
        } => {
            push_jww_entity_warning(
                diagnostics,
                file,
                record,
                if measurement.is_some() {
                    "jww.dimension_geometry_expanded"
                } else {
                    "jww.dimension_style_approximated"
                },
                if measurement.is_some() {
                    "Dimension is expanded to evaluated lines, arcs and text."
                } else {
                    "dimension style semantics are approximated by JWW v600 fields"
                },
            );
            if *text_mirror_y {
                push_jww_entity_warning(
                    diagnostics,
                    file,
                    record,
                    "jww.mirrored_text_approximated",
                    "mirrored dimension text is exported without mirroring",
                );
            }
            if let Some(value) = value {
                check_cp932(diagnostics, file, record, value);
            }
            if let Some(dimension_style) = project.styles.dimension_styles.get(style)
                && let Some(text_style) =
                    project.styles.text_styles.get(&dimension_style.text_style)
                && text_style.font_family != "MS Gothic"
            {
                push_jww_entity_warning(
                    diagnostics,
                    file,
                    record,
                    "jww.font_substituted",
                    "font is substituted with MS Gothic in JWW v600",
                );
            }
        }
        Entity::Text {
            value,
            style,
            mirror_y,
            writing_mode,
            ..
        } => {
            if *writing_mode == cad_model::TextWritingMode::VerticalUpright {
                push_jww_entity_warning(
                    diagnostics,
                    file,
                    record,
                    "jww.upright_text_expanded",
                    "upright annotation columns expand to positioned single-character records; native vertical text semantics are not preserved",
                );
            }
            if *mirror_y {
                push_jww_entity_warning(
                    diagnostics,
                    file,
                    record,
                    "jww.mirrored_text_approximated",
                    "mirrored text is exported without mirroring",
                );
            }
            check_cp932(diagnostics, file, record, value);
            if project
                .styles
                .text_styles
                .get(style)
                .is_some_and(|style| style.font_family != "MS Gothic")
            {
                push_jww_entity_warning(
                    diagnostics,
                    file,
                    record,
                    "jww.font_substituted",
                    "font is substituted with MS Gothic in JWW v600",
                );
            }
        }
        _ => {}
    }
}

fn check_jww_entity_style(
    diagnostics: &mut Vec<CheckDiagnostic>,
    project: &ProjectSource,
    file: &str,
    record: &EntityRecord,
) {
    let Some(layer) = project.layers.layers.get(record.entity.layer()) else {
        return;
    };
    let (mut color_id, line_type_id, line_width) = record
        .entity
        .pen()
        .and_then(|pen_id| project.styles.pens.get(pen_id))
        .map_or((&layer.color, &layer.line_type, layer.line_width), |pen| {
            (&pen.color, &pen.line_type, pen.line_width)
        });
    if let Entity::Hatch {
        pattern,
        fill: Some(fill),
        ..
    } = &record.entity
        && pattern != "solid"
    {
        color_id = fill;
    }
    let color_supported = color_id
        .strip_prefix("jww_color_")
        .and_then(|value| value.parse::<u16>().ok())
        .is_some()
        || project.styles.colors.get(color_id).is_some_and(|color| {
            matches!(
                color.rgb.to_ascii_uppercase().as_str(),
                "#000000"
                    | "#FF0000"
                    | "#00AA00"
                    | "#0000FF"
                    | "#FFFF00"
                    | "#FF00FF"
                    | "#00FFFF"
                    | "#FFFFFF"
            )
        });
    if !color_supported {
        push_jww_entity_warning(
            diagnostics,
            file,
            record,
            "jww.stroke_color_approximated",
            "stroke color is mapped to the nearest supported JWW pen color",
        );
    }
    let line_type_supported = line_type_id == "solid"
        || line_type_id
            .strip_prefix("jww_line_")
            .and_then(|value| value.parse::<u8>().ok())
            .is_some();
    if !line_type_supported {
        push_jww_entity_warning(
            diagnostics,
            file,
            record,
            "jww.line_type_approximated",
            "line type is mapped to the JWW solid line type",
        );
    }
    if line_width > f64::from(u16::MAX) / 100.0 {
        push_jww_entity_warning(
            diagnostics,
            file,
            record,
            "jww.line_width_clamped",
            "line width exceeds the JWW v600 field and will be clamped",
        );
    }
}

fn check_cp932_metadata(
    diagnostics: &mut Vec<CheckDiagnostic>,
    file: &str,
    field: &str,
    value: &str,
) {
    if SHIFT_JIS.encode(value).2 {
        push_jww_diagnostic(
            diagnostics,
            Severity::Warning,
            file,
            None,
            Some(field.to_owned()),
            "jww.unencodable_text_replaced",
            format!("{field} contains characters that will be replaced during CP932 encoding"),
        );
    }
}

fn jww_record_count(entity: &Entity) -> usize {
    match entity {
        Entity::Polyline { points, closed, .. } => {
            points.len().saturating_sub(1)
                + usize::from(*closed && points.len() > 2 && points.last() != points.first())
        }
        Entity::Hatch { loops, .. } => loops
            .iter()
            .map(|points| points.len().saturating_sub(2))
            .sum(),
        _ => 1,
    }
}

fn check_cp932(
    diagnostics: &mut Vec<CheckDiagnostic>,
    file: &str,
    record: &EntityRecord,
    value: &str,
) {
    if SHIFT_JIS.encode(value).2 {
        push_jww_entity_warning(
            diagnostics,
            file,
            record,
            "jww.unencodable_text_replaced",
            "text contains characters that will be replaced during CP932 encoding",
        );
    }
}

fn push_jww_entity_warning(
    diagnostics: &mut Vec<CheckDiagnostic>,
    file: &str,
    record: &EntityRecord,
    code: &str,
    message: &str,
) {
    push_jww_diagnostic(
        diagnostics,
        Severity::Warning,
        file,
        Some(record),
        None,
        code,
        message.to_owned(),
    );
}

fn push_jww_diagnostic(
    diagnostics: &mut Vec<CheckDiagnostic>,
    severity: Severity,
    file: &str,
    record: Option<&EntityRecord>,
    field: Option<String>,
    code: &str,
    message: String,
) {
    diagnostics.push(CheckDiagnostic {
        severity,
        file: file.to_owned(),
        line: record.map(|record| record.line),
        entity_id: record.map(|record| record.entity.id().as_str().to_owned()),
        field,
        code: code.to_owned(),
        message,
    });
}

struct Checker<'a> {
    project: &'a ProjectSource,
    entity_index: &'a cad_model::ProjectEntityIndex<'a>,
    diagnostics: Vec<CheckDiagnostic>,
}

impl<'a> Checker<'a> {
    fn new(
        project: &'a ProjectSource,
        entity_index: &'a cad_model::ProjectEntityIndex<'a>,
    ) -> Self {
        Self {
            project,
            entity_index,
            diagnostics: Vec::new(),
        }
    }

    fn check(&mut self) {
        if self.project.drawings.is_empty() {
            self.push_diagnostic(
                "drawings",
                "project.missing_drawing",
                None,
                "project must contain at least one drawing".to_owned(),
            );
        }
        self.check_layer_definitions();
        self.check_style_definitions();
        self.check_layouts();
        self.check_blocks();
        self.check_entities();
    }

    fn check_layer_definitions(&mut self) {
        if let Some(active_layer) = &self.project.layers.active_layer
            && !self.project.layers.layers.contains_key(active_layer)
        {
            self.push_project(
                "reference.undefined_active_layer",
                Some("active_layer".to_owned()),
                format!("active_layer references undefined layer {active_layer:?}"),
            );
        }
        for (layer_id, layer) in &self.project.layers.layers {
            if let Some(group) = &layer.group
                && !self.project.layers.groups.contains_key(group)
            {
                self.push_project(
                    "reference.undefined_layer_group",
                    Some(format!("layers.{layer_id}.group")),
                    format!("layer {layer_id:?} references undefined group {group:?}"),
                );
            }
            if !self.project.styles.colors.contains_key(&layer.color) {
                self.push_project(
                    "reference.undefined_color",
                    Some(format!("layers.{layer_id}.color")),
                    format!(
                        "layer {layer_id:?} references undefined color {:?}",
                        layer.color
                    ),
                );
            }
            if !self
                .project
                .styles
                .line_types
                .contains_key(&layer.line_type)
            {
                self.push_project(
                    "reference.undefined_line_type",
                    Some(format!("layers.{layer_id}.line_type")),
                    format!(
                        "layer {layer_id:?} references undefined line_type {:?}",
                        layer.line_type
                    ),
                );
            }
            if !layer.line_width.is_finite() || layer.line_width <= 0.0 {
                self.push_project(
                    "layer.invalid_line_width",
                    Some(format!("layers.{layer_id}.line_width")),
                    format!("layer {layer_id:?} has non-positive line_width"),
                );
            }
        }
        for (group_id, group) in &self.project.layers.groups {
            if !group.scale_denominator.is_finite() || group.scale_denominator <= 0.0 {
                self.push_project(
                    "layer_group.invalid_scale_denominator",
                    Some(format!("groups.{group_id}.scale_denominator")),
                    format!("layer group {group_id:?} has a non-finite or non-positive scale"),
                );
            }
        }
        for (pen_id, pen) in &self.project.styles.pens {
            if !self.project.styles.colors.contains_key(&pen.color) {
                self.push_project(
                    "reference.undefined_pen_color",
                    Some(format!("pens.{pen_id}.color")),
                    format!("pen {pen_id:?} references undefined color {:?}", pen.color),
                );
            }
            if !self.project.styles.line_types.contains_key(&pen.line_type) {
                self.push_project(
                    "reference.undefined_pen_line_type",
                    Some(format!("pens.{pen_id}.line_type")),
                    format!(
                        "pen {pen_id:?} references undefined line type {:?}",
                        pen.line_type
                    ),
                );
            }
            if !pen.line_width.is_finite() || pen.line_width <= 0.0 {
                self.push_project(
                    "pen.invalid_line_width",
                    Some(format!("pens.{pen_id}.line_width")),
                    format!("pen {pen_id:?} has non-positive line_width"),
                );
            }
        }
    }

    fn check_style_definitions(&mut self) {
        for (color_id, color) in &self.project.styles.colors {
            if !is_rgb_hex(&color.rgb) {
                self.push_style(
                    "style.invalid_rgb",
                    Some(format!("colors.{color_id}.rgb")),
                    format!("color {color_id:?} must use #RRGGBB"),
                );
            }
            if color
                .print_rgb
                .as_deref()
                .is_some_and(|rgb| !is_rgb_hex(rgb))
            {
                self.push_style(
                    "style.invalid_print_rgb",
                    Some(format!("colors.{color_id}.print_rgb")),
                    format!("color {color_id:?} print_rgb must use #RRGGBB"),
                );
            }
            if !color.print_width.is_finite() || color.print_width <= 0.0 {
                self.push_style(
                    "style.invalid_print_width",
                    Some(format!("colors.{color_id}.print_width")),
                    format!("color {color_id:?} has a non-finite or non-positive print width"),
                );
            }
        }
        for (line_type_id, line_type) in &self.project.styles.line_types {
            if line_type
                .dash
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
            {
                self.push_style(
                    "style.invalid_dash",
                    Some(format!("line_types.{line_type_id}.dash")),
                    format!(
                        "line type {line_type_id:?} contains a non-finite or non-positive dash"
                    ),
                );
            }
        }
        for (style_id, style) in &self.project.styles.text_styles {
            if style.font_family.trim().is_empty()
                || !style.height.is_finite()
                || style.height <= 0.0
                || !style.width.is_finite()
                || style.width <= 0.0
                || !style.spacing.is_finite()
                || style.spacing < 0.0
            {
                self.push_style(
                    "style.invalid_text_style",
                    Some(format!("text_styles.{style_id}")),
                    format!("text style {style_id:?} has invalid font or metrics"),
                );
            }
        }
        for (style_id, style) in &self.project.styles.dimension_styles {
            if !self
                .project
                .styles
                .text_styles
                .contains_key(&style.text_style)
            {
                self.push_style(
                    "reference.undefined_dimension_text_style",
                    Some(format!("dimension_styles.{style_id}.text_style")),
                    format!(
                        "dimension style {style_id:?} references undefined text style {:?}",
                        style.text_style
                    ),
                );
            }
            if !style.arrow_size.is_finite()
                || style.arrow_size <= 0.0
                || !style.extension_gap.is_finite()
                || style.extension_gap < 0.0
                || style.unit.trim().is_empty()
            {
                self.push_style(
                    "style.invalid_dimension_style",
                    Some(format!("dimension_styles.{style_id}")),
                    format!("dimension style {style_id:?} has invalid metrics or unit"),
                );
            }
        }
    }

    fn check_layouts(&mut self) {
        for drawing in &self.project.drawings {
            let layouts_file = format!("drawings/{}/layouts.toml", drawing.name);
            if drawing.layouts.layouts.is_empty() {
                self.push_diagnostic(
                    &layouts_file,
                    "layout.missing",
                    Some("layouts".to_owned()),
                    "at least one layout is required".to_owned(),
                );
            }
            if !drawing
                .layouts
                .layouts
                .contains_key(&drawing.layouts.active_layout)
            {
                self.push_diagnostic(
                    &layouts_file,
                    "layout.undefined_active",
                    Some("active_layout".to_owned()),
                    format!(
                        "active_layout references undefined layout {:?}",
                        drawing.layouts.active_layout
                    ),
                );
            }
            for (layout_id, layout) in &drawing.layouts.layouts {
                if !layout.viewports.is_empty()
                    && let Err(message) = cad_model::validate_layout_viewports(self.project, layout)
                {
                    self.push_diagnostic(
                        &layouts_file,
                        "layout.invalid_viewports",
                        Some(format!("layouts.{layout_id}.viewports")),
                        message,
                    );
                }
                if !matches!(layout.paper.as_str(), "A0" | "A1" | "A2" | "A3" | "A4") {
                    self.push_diagnostic(
                        &layouts_file,
                        "layout.invalid_paper",
                        Some(format!("layouts.{layout_id}.paper")),
                        format!("unsupported paper {:?}", layout.paper),
                    );
                }
                if cad_model::parse_layout_scale(&layout.scale).is_none() {
                    self.push_diagnostic(
                        &layouts_file,
                        "layout.invalid_scale",
                        Some(format!("layouts.{layout_id}.scale")),
                        "scale must be a finite positive ratio such as 1:100".to_owned(),
                    );
                }
                if layout.origin.iter().any(|value| !value.is_finite())
                    || layout
                        .margins
                        .iter()
                        .any(|value| !value.is_finite() || *value < 0.0)
                    || layout.plot_area.is_some_and(|area| {
                        area.iter().any(|value| !value.is_finite())
                            || area[0] >= area[2]
                            || area[1] >= area[3]
                    })
                {
                    self.push_diagnostic(
                        &layouts_file,
                        "layout.invalid_range",
                        Some(format!("layouts.{layout_id}")),
                        "layout origin, margins, and plot_area must be finite and ordered"
                            .to_owned(),
                    );
                }
                if let Some((paper_width, paper_height)) = cad_model::layout_paper_size_mm(layout)
                    && layout
                        .margins
                        .iter()
                        .all(|value| value.is_finite() && *value >= 0.0)
                    && (layout.margins[0] + layout.margins[2] >= paper_width
                        || layout.margins[1] + layout.margins[3] >= paper_height)
                {
                    self.push_diagnostic(
                        &layouts_file,
                        "layout.margins_exhaust_paper",
                        Some(format!("layouts.{layout_id}.margins")),
                        "layout margins must leave a positive printable paper area".to_owned(),
                    );
                }
            }
        }
    }

    fn check_entities(&mut self) {
        let total_entities: usize = self
            .project
            .blocks
            .values()
            .map(|b| b.entities.len())
            .sum::<usize>()
            + self
                .project
                .drawings
                .iter()
                .map(|d| d.entities.len())
                .sum::<usize>();
        let mut files = Vec::with_capacity(self.project.blocks.len() + self.project.drawings.len());
        let mut ids = HashMap::<&'a str, usize>::with_capacity(total_entities);

        for (block_id, definition) in &self.project.blocks {
            let file_idx = files.len();
            files.push(format!("blocks/{block_id}/entities.ndjson"));
            for record in &definition.entities {
                let id = record.entity.id().as_str();
                if let Some(&first_idx) = ids.get(id) {
                    let file = files[file_idx].clone();
                    let first_file = files[first_idx].clone();
                    self.push_entity(
                        &file,
                        record,
                        "reference.duplicate_id",
                        Some("id"),
                        format!("entity id {id:?} already appears in {first_file}"),
                    );
                } else {
                    ids.insert(id, file_idx);
                }
            }
        }

        const PARALLEL_ENTITY_THRESHOLD: usize = 1024;
        if total_entities >= PARALLEL_ENTITY_THRESHOLD {
            use rayon::prelude::*;
            let mut drawing_dups: Vec<(String, Vec<Option<usize>>)> =
                Vec::with_capacity(self.project.drawings.len());
            for drawing in &self.project.drawings {
                let file_idx = files.len();
                let file = self.entity_file(&drawing.name);
                files.push(file.clone());
                let mut dups = Vec::with_capacity(drawing.entities.len());
                for record in &drawing.entities {
                    let id = record.entity.id().as_str();
                    if let Some(&first_idx) = ids.get(id) {
                        dups.push(Some(first_idx));
                    } else {
                        ids.insert(id, file_idx);
                        dups.push(None);
                    }
                }
                drawing_dups.push((file, dups));
            }
            let project = self.project;
            let entity_index = self.entity_index;
            let files_ref = &files;
            let per_drawing_diags: Vec<Vec<CheckDiagnostic>> = self
                .project
                .drawings
                .par_iter()
                .zip(drawing_dups.par_iter())
                .map(|(drawing, (file, dups))| {
                    const CHUNK_SIZE: usize = 256;
                    if drawing.entities.len() >= CHUNK_SIZE * 2 {
                        drawing
                            .entities
                            .par_chunks(CHUNK_SIZE)
                            .zip(dups.par_chunks(CHUNK_SIZE))
                            .flat_map(|(rec_chunk, dup_chunk)| {
                                let mut local = Checker::new(project, entity_index);
                                for (record, dup_first_idx) in
                                    rec_chunk.iter().zip(dup_chunk.iter())
                                {
                                    if let Some(first_idx) = dup_first_idx {
                                        let id = record.entity.id().as_str();
                                        let first_file = &files_ref[*first_idx];
                                        local.push_entity(
                                            file,
                                            record,
                                            "reference.duplicate_id",
                                            Some("id"),
                                            format!(
                                                "entity id {id:?} already appears in {first_file}"
                                            ),
                                        );
                                    }
                                    local.check_entity_references(file, record);
                                    local.check_entity_geometry(file, record);
                                    local.check_annotation_layer(file, record);
                                }
                                local.diagnostics
                            })
                            .collect()
                    } else {
                        let mut local = Checker::new(project, entity_index);
                        for (record, dup_first_idx) in drawing.entities.iter().zip(dups.iter()) {
                            if let Some(first_idx) = dup_first_idx {
                                let id = record.entity.id().as_str();
                                let first_file = &files_ref[*first_idx];
                                local.push_entity(
                                    file,
                                    record,
                                    "reference.duplicate_id",
                                    Some("id"),
                                    format!("entity id {id:?} already appears in {first_file}"),
                                );
                            }
                            local.check_entity_references(file, record);
                            local.check_entity_geometry(file, record);
                            local.check_annotation_layer(file, record);
                        }
                        local.diagnostics
                    }
                })
                .collect();
            for diags in per_drawing_diags {
                self.diagnostics.extend(diags);
            }
            return;
        }

        for drawing in &self.project.drawings {
            let file_idx = files.len();
            let file = self.entity_file(&drawing.name);
            files.push(file.clone());
            for record in &drawing.entities {
                let id = record.entity.id().as_str();
                if let Some(&first_idx) = ids.get(id) {
                    let first_file = files[first_idx].clone();
                    self.push_entity(
                        &file,
                        record,
                        "reference.duplicate_id",
                        Some("id"),
                        format!("entity id {id:?} already appears in {first_file}"),
                    );
                } else {
                    ids.insert(id, file_idx);
                }

                self.check_entity_references(&file, record);
                self.check_entity_geometry(&file, record);
                self.check_annotation_layer(&file, record);
            }
        }
    }

    fn check_blocks(&mut self) {
        let mut dependencies = BTreeMap::<String, Vec<String>>::new();
        for (block_id, definition) in &self.project.blocks {
            let file = format!("blocks/{block_id}/entities.ndjson");
            let mut refs = Vec::new();
            for record in &definition.entities {
                self.check_entity_references(&file, record);
                self.check_entity_geometry(&file, record);
                if let Entity::BlockRef { block, .. } = &record.entity {
                    refs.push(block.clone());
                }
            }
            dependencies.insert(block_id.clone(), refs);
        }
        let mut reported = BTreeSet::new();
        for block_id in self.project.blocks.keys() {
            let mut stack = Vec::new();
            if let Some(cycle) = block_cycle(block_id, &dependencies, &mut stack, 0)
                && reported.insert(block_id.clone())
            {
                self.push_diagnostic(
                    &format!("blocks/{block_id}/definition.toml"),
                    "reference.block_cycle",
                    Some("entities".to_owned()),
                    format!("block definition cycle detected: {}", cycle.join(" -> ")),
                );
            }
        }
    }

    fn check_entity_references(&mut self, file: &str, record: &EntityRecord) {
        let layer = record.entity.layer();
        if !self.project.layers.layers.contains_key(layer) {
            self.push_entity(
                file,
                record,
                "reference.undefined_layer",
                Some("layer"),
                format!("entity references undefined layer {layer:?}"),
            );
        }
        if let Some(pen) = record.entity.pen()
            && !self.project.styles.pens.contains_key(pen)
        {
            self.push_entity(
                file,
                record,
                "reference.undefined_pen",
                Some("pen"),
                format!("entity references undefined pen {pen:?}"),
            );
        }

        match &record.entity {
            Entity::Text {
                style,
                writing_mode,
                value,
                at,
                rotation_deg,
                mirror_y,
                ..
            } => {
                if *writing_mode == cad_model::TextWritingMode::VerticalUpright {
                    if value
                        .chars()
                        .any(|character| character.is_control() && character != '\n')
                    {
                        self.push_entity(
                            file,
                            record,
                            "text.invalid_upright_control",
                            Some("value"),
                            "upright text supports LF columns but no other control characters"
                                .into(),
                        );
                    }
                    if let Some(style) = self.project.styles.text_styles.get(style)
                        && cad_model::upright_text_bbox(*at, *rotation_deg, *mirror_y, value, style)
                            .is_none()
                    {
                        self.push_entity(
                            file,
                            record,
                            "text.invalid_upright_extent",
                            Some("value"),
                            "upright text layout has non-finite coordinates".into(),
                        );
                    }
                }
                if !self.project.styles.text_styles.contains_key(style) {
                    self.push_entity(
                        file,
                        record,
                        "reference.undefined_text_style",
                        Some("style"),
                        format!("text entity references undefined text style {style:?}"),
                    );
                }
            }
            Entity::Dimension { style, .. } => {
                if let Err(message) = cad_model::evaluate_dimension_with_index(
                    self.project,
                    self.entity_index,
                    &record.entity,
                ) {
                    self.push_entity(
                        file,
                        record,
                        "dimension.invalid_reference",
                        Some("measurement"),
                        message,
                    );
                }
                if !self.project.styles.dimension_styles.contains_key(style) {
                    self.push_entity(
                        file,
                        record,
                        "reference.undefined_dimension_style",
                        Some("style"),
                        format!("dimension entity references undefined dimension style {style:?}"),
                    );
                }
            }
            Entity::BlockRef { block, .. } => {
                if !self.project.blocks.contains_key(block) {
                    self.push_entity(
                        file,
                        record,
                        "reference.undefined_block",
                        Some("block"),
                        format!("block_ref entity references undefined block {block:?}"),
                    );
                }
            }
            Entity::Solid { fill, .. } | Entity::CurveSolid { fill, .. } => {
                if !self.project.styles.colors.contains_key(fill) {
                    self.push_entity(
                        file,
                        record,
                        "reference.undefined_fill",
                        Some("fill"),
                        format!("solid entity references undefined fill color {fill:?}"),
                    );
                }
            }
            Entity::Hatch { .. } => {
                if let Err(error) = cad_model::validate_hatch(self.project, &record.entity) {
                    self.push_entity(
                        file,
                        record,
                        "hatch.invalid",
                        Some(error.field),
                        error.to_string(),
                    );
                }
            }
            Entity::Line { .. }
            | Entity::Polyline { .. }
            | Entity::Arc { .. }
            | Entity::Circle { .. }
            | Entity::Ellipse { .. }
            | Entity::Point { .. } => {}
        }
    }

    fn check_entity_geometry(&mut self, file: &str, record: &EntityRecord) {
        if entity_bbox(&record.entity).is_none() {
            self.push_entity(
                file,
                record,
                "geometry.invalid_bbox",
                None,
                "entity does not produce a finite bounding box".to_owned(),
            );
        }

        match &record.entity {
            Entity::Line { p1, p2, .. } => {
                if distance(*p1, *p2) <= EPSILON_MM {
                    self.push_entity(
                        file,
                        record,
                        "geometry.zero_length",
                        Some("p2"),
                        "line length is zero or below epsilon".to_owned(),
                    );
                }
            }
            Entity::Polyline { points, closed, .. } => {
                self.check_polyline(file, record, points, *closed);
            }
            Entity::Arc {
                radius,
                start_deg,
                end_deg,
                ..
            } => {
                if !radius.is_finite() || *radius <= EPSILON_MM {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_arc",
                        Some("radius"),
                        "arc radius is zero or below epsilon".to_owned(),
                    );
                }
                let span = (*end_deg - *start_deg).abs();
                if !start_deg.is_finite()
                    || !end_deg.is_finite()
                    || !span.is_finite()
                    || span <= 0.0
                    || span > 360.0 + EPSILON_DEG
                {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_arc",
                        Some("end_deg"),
                        "arc span must be finite, greater than zero, and at most 360 degrees"
                            .to_owned(),
                    );
                }
            }
            Entity::Circle { radius, .. } => {
                if !radius.is_finite() || *radius <= EPSILON_MM {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_circle",
                        Some("radius"),
                        "circle radius is zero or below epsilon".to_owned(),
                    );
                }
            }
            Entity::Ellipse {
                radius_x,
                radius_y,
                start_deg,
                end_deg,
                ..
            } => {
                if *radius_x <= EPSILON_MM || *radius_y <= EPSILON_MM {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_ellipse",
                        Some(if *radius_x <= EPSILON_MM {
                            "radius_x"
                        } else {
                            "radius_y"
                        }),
                        "ellipse radius is zero or below epsilon".to_owned(),
                    );
                }
                let span = (*end_deg - *start_deg).abs();
                if !span.is_finite() || span <= 0.0 || span > 360.0 + EPSILON_DEG {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_ellipse",
                        Some("end_deg"),
                        "ellipse arc span must be greater than zero and at most 360 degrees"
                            .to_owned(),
                    );
                }
            }
            Entity::Point { scale, .. } => {
                if !scale.is_finite() || *scale <= 0.0 {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_point",
                        Some("scale"),
                        "point scale must be finite and positive".to_owned(),
                    );
                }
            }
            Entity::Solid { points, .. } => {
                if !(3..=4).contains(&points.len()) {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_solid",
                        Some("points"),
                        "solid must contain three or four points".to_owned(),
                    );
                }
                let ring = dedup_closed_ring(points);
                if polygon_is_degenerate(points)
                    || ring.len() < 3
                    || has_self_intersection(&ring, true)
                {
                    self.push_entity(
                        file,
                        record,
                        "geometry.degenerate_solid",
                        Some("points"),
                        "solid points must be distinct, non-intersecting, and enclose a non-zero area"
                            .to_owned(),
                    );
                }
            }
            Entity::CurveSolid {
                radius,
                flatness,
                start_deg,
                end_deg,
                solid_param,
                ..
            } => {
                if !radius.is_finite()
                    || !flatness.is_finite()
                    || *radius <= EPSILON_MM
                    || flatness.abs() <= EPSILON_MM
                {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_curve_solid",
                        Some("radius"),
                        "curve solid radius and flatness must be finite and non-zero".to_owned(),
                    );
                }
                let span = (*end_deg - *start_deg).abs();
                if !span.is_finite() || span <= 0.0 || span > 360.0 + EPSILON_DEG {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_curve_solid",
                        Some("end_deg"),
                        "curve solid span must be greater than zero and at most 360 degrees"
                            .to_owned(),
                    );
                }
                if !solid_param.is_finite() || *solid_param < 0.0 || *solid_param >= radius.abs() {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_curve_solid",
                        Some("solid_param"),
                        "curve solid inner parameter must be non-negative and below radius"
                            .to_owned(),
                    );
                }
            }
            Entity::Text { rotation_deg, .. } => {
                self.check_finite_entity_value(file, record, "rotation_deg", *rotation_deg);
            }
            Entity::Dimension {
                p1,
                p2,
                measurement,
                offset,
                text_rotation_deg,
                ..
            } => {
                if measurement.is_none() && distance(*p1, *p2) <= EPSILON_MM {
                    self.push_entity(
                        file,
                        record,
                        "geometry.zero_dimension",
                        Some("p2"),
                        "dimension points must not coincide".to_owned(),
                    );
                }
                self.check_finite_entity_value(file, record, "offset", *offset);
                self.check_finite_entity_value(
                    file,
                    record,
                    "text_rotation_deg",
                    *text_rotation_deg,
                );
            }
            Entity::BlockRef {
                rotation_deg,
                scale,
                ..
            } => {
                self.check_finite_entity_value(file, record, "rotation_deg", *rotation_deg);
                if !scale.is_finite() || *scale <= 0.0 {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_block_scale",
                        Some("scale"),
                        "block scale must be finite and positive".to_owned(),
                    );
                }
            }
            Entity::Hatch {
                loops,
                angle_deg,
                scale,
                ..
            } => {
                self.check_finite_entity_value(file, record, "angle_deg", *angle_deg);
                if !scale.is_finite() || *scale <= EPSILON_MM {
                    self.push_entity(
                        file,
                        record,
                        "geometry.invalid_hatch_scale",
                        Some("scale"),
                        "hatch scale must be finite and positive".to_owned(),
                    );
                }
                if loops.is_empty() {
                    self.push_entity(
                        file,
                        record,
                        "geometry.empty_hatch",
                        Some("loops"),
                        "hatch must contain at least one boundary loop".to_owned(),
                    );
                }
                for loop_points in loops {
                    if loop_points.len() < 3 {
                        self.push_entity(
                            file,
                            record,
                            "geometry.invalid_hatch_loop",
                            Some("loops"),
                            "hatch boundary loop must contain at least three points".to_owned(),
                        );
                        continue;
                    }
                    if loop_points
                        .iter()
                        .any(|point| !point[0].is_finite() || !point[1].is_finite())
                    {
                        self.push_entity(
                            file,
                            record,
                            "geometry.non_finite",
                            Some("loops"),
                            "hatch boundary points must be finite".to_owned(),
                        );
                    }
                    if polygon_is_degenerate(loop_points) {
                        self.push_entity(
                            file,
                            record,
                            "geometry.degenerate_hatch",
                            Some("loops"),
                            "hatch boundary loop must enclose a non-zero area".to_owned(),
                        );
                    }
                    if has_self_intersection(loop_points, true) {
                        self.push_entity(
                            file,
                            record,
                            "geometry.hatch_self_intersection",
                            Some("loops"),
                            "hatch boundary loop has intersecting segments".to_owned(),
                        );
                    }
                }
            }
        }
    }

    fn check_finite_entity_value(
        &mut self,
        file: &str,
        record: &EntityRecord,
        field: &str,
        value: f64,
    ) {
        if !value.is_finite() {
            self.push_entity(
                file,
                record,
                "geometry.non_finite",
                Some(field),
                format!("{field} must be finite"),
            );
        }
    }

    fn check_polyline(
        &mut self,
        file: &str,
        record: &EntityRecord,
        points: &[[f64; 2]],
        closed: bool,
    ) {
        if points.len() < 2 {
            self.push_entity(
                file,
                record,
                "geometry.zero_length",
                Some("points"),
                "polyline must contain at least two points".to_owned(),
            );
            return;
        }

        for window in points.windows(2) {
            let segment_len = distance(window[0], window[1]);
            if segment_len <= EPSILON_MM {
                self.push_entity(
                    file,
                    record,
                    "geometry.zero_length",
                    Some("points"),
                    "polyline contains a zero-length segment".to_owned(),
                );
            } else if segment_len < 1.0 {
                self.push_entity(
                    file,
                    record,
                    "geometry.tiny_gap",
                    Some("points"),
                    "polyline contains a segment shorter than 1mm".to_owned(),
                );
            }
        }

        if closed && distance(points[0], points[points.len() - 1]) > EPSILON_MM {
            self.push_entity(
                file,
                record,
                "geometry.open_closed_polyline",
                Some("closed"),
                "closed polyline does not return to its first point".to_owned(),
            );
        }

        if has_self_intersection(points, closed) {
            self.push_entity(
                file,
                record,
                "geometry.self_intersection",
                Some("points"),
                "polyline has intersecting non-adjacent segments".to_owned(),
            );
        }
    }

    fn check_annotation_layer(&mut self, file: &str, record: &EntityRecord) {
        let is_annotation = matches!(
            record.entity,
            Entity::Text { .. } | Entity::Dimension { .. }
        );
        if !is_annotation {
            return;
        }

        let Some(layer) = self.project.layers.layers.get(record.entity.layer()) else {
            return;
        };
        if !layer.printable {
            self.push_entity(
                file,
                record,
                "layer.non_print_annotation",
                Some("layer"),
                "text or dimension entity is placed on a non-printable layer".to_owned(),
            );
        }
    }

    fn entity_file(&self, drawing_name: &str) -> String {
        format!("drawings/{drawing_name}/entities.ndjson")
    }

    fn push_project(&mut self, code: &str, field: Option<String>, message: String) {
        self.push_diagnostic("rules/layers.toml", code, field, message);
    }

    fn push_style(&mut self, code: &str, field: Option<String>, message: String) {
        self.push_diagnostic("rules/styles.toml", code, field, message);
    }

    fn push_diagnostic(&mut self, file: &str, code: &str, field: Option<String>, message: String) {
        self.diagnostics.push(CheckDiagnostic {
            severity: Severity::Error,
            file: file.to_owned(),
            line: None,
            entity_id: None,
            field,
            code: code.to_owned(),
            message,
        });
    }

    fn push_entity(
        &mut self,
        file: &str,
        record: &EntityRecord,
        code: &str,
        field: Option<&str>,
        message: String,
    ) {
        self.diagnostics.push(CheckDiagnostic {
            severity: Severity::Error,
            file: file.to_owned(),
            line: Some(record.line),
            entity_id: Some(record.entity.id().as_str().to_owned()),
            field: field.map(str::to_owned),
            code: code.to_owned(),
            message,
        });
    }
}

fn parse_error_field(message: &str) -> Option<String> {
    for prefix in ["unknown field `", "missing field `"] {
        if let Some(rest) = message.split_once(prefix).map(|(_, rest)| rest) {
            return rest.split_once('`').map(|(field, _)| field.to_owned());
        }
    }
    None
}

fn model_error_to_diagnostic(root: &Path, error: &ModelError) -> CheckDiagnostic {
    match error {
        ModelError::Read { path, .. }
        | ModelError::ListDir { path, .. }
        | ModelError::Toml { path, .. }
        | ModelError::UnsafeSourcePath { path, .. }
        | ModelError::JwwPreservation { path, .. } => CheckDiagnostic {
            severity: Severity::Error,
            file: relative_path(root, path),
            line: None,
            entity_id: None,
            field: None,
            code: model_error_code(error).to_owned(),
            message: error.to_string(),
        },
        ModelError::Ndjson { path, line, source } => CheckDiagnostic {
            severity: Severity::Error,
            file: relative_path(root, path),
            line: Some(*line),
            entity_id: None,
            field: parse_error_field(&source.to_string()),
            code: "format.invalid_ndjson".to_owned(),
            message: error.to_string(),
        },
        ModelError::EmptyNdjsonLine { path, line } => CheckDiagnostic {
            severity: Severity::Error,
            file: relative_path(root, path),
            line: Some(*line),
            entity_id: None,
            field: None,
            code: "format.empty_ndjson_line".to_owned(),
            message: error.to_string(),
        },
        ModelError::UnsupportedSchema {
            path,
            line,
            found: _,
            expected: _,
        } => CheckDiagnostic {
            severity: Severity::Error,
            file: relative_path(root, path),
            line: *line,
            entity_id: None,
            field: Some("schema_version".to_owned()),
            code: "format.unsupported_schema".to_owned(),
            message: error.to_string(),
        },
        ModelError::InvalidEntityId { .. } => CheckDiagnostic {
            severity: Severity::Error,
            file: ".".to_owned(),
            line: None,
            entity_id: None,
            field: Some("id".to_owned()),
            code: "format.invalid_entity_id".to_owned(),
            message: error.to_string(),
        },
    }
}

fn model_error_code(error: &ModelError) -> &'static str {
    match error {
        ModelError::Read { .. } | ModelError::ListDir { .. } => "format.missing_file",
        ModelError::Toml { .. } => "format.invalid_toml",
        ModelError::Ndjson { .. } => "format.invalid_ndjson",
        ModelError::EmptyNdjsonLine { .. } => "format.empty_ndjson_line",
        ModelError::UnsupportedSchema { .. } => "format.unsupported_schema",
        ModelError::InvalidEntityId { .. } => "format.invalid_entity_id",
        ModelError::UnsafeSourcePath { .. } => "security.unsafe_source_path",
        ModelError::JwwPreservation { .. } => "format.invalid_jww_preservation",
    }
}

fn block_cycle(
    current: &str,
    dependencies: &BTreeMap<String, Vec<String>>,
    stack: &mut Vec<String>,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > 32 {
        let mut cycle = stack.clone();
        cycle.push(current.to_owned());
        return Some(cycle);
    }
    if let Some(index) = stack.iter().position(|id| id == current) {
        let mut cycle = stack[index..].to_vec();
        cycle.push(current.to_owned());
        return Some(cycle);
    }
    stack.push(current.to_owned());
    let result = dependencies
        .get(current)
        .into_iter()
        .flat_map(|refs| refs.iter())
        .find_map(|next| block_cycle(next, dependencies, stack, depth + 1));
    stack.pop();
    result
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    (dx * dx + dy * dy).sqrt()
}

fn is_rgb_hex(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

fn polygon_is_degenerate(points: &[[f64; 2]]) -> bool {
    if points.len() < 3
        || points
            .iter()
            .any(|point| point.iter().any(|value| !value.is_finite()))
    {
        return true;
    }
    let mut unique = BTreeSet::new();
    for point in points {
        unique.insert((point[0].to_bits(), point[1].to_bits()));
    }
    if unique.len() < 3 {
        return true;
    }
    let area_twice: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    area_twice.abs() <= EPSILON_MM * EPSILON_MM
}

fn dedup_closed_ring(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut ring: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &point in points {
        if !point[0].is_finite() || !point[1].is_finite() {
            return points.to_vec();
        }
        if ring
            .last()
            .is_none_or(|prev| distance(*prev, point) > EPSILON_MM)
        {
            ring.push(point);
        }
    }
    while ring.len() > 1 && distance(ring[0], *ring.last().unwrap()) <= EPSILON_MM {
        ring.pop();
    }
    ring
}

fn has_self_intersection(points: &[[f64; 2]], closed: bool) -> bool {
    // Invalid coordinates are diagnosed separately; never feed them to the spatial index.
    if points.iter().flatten().any(|value| !value.is_finite()) {
        return false;
    }
    let mut segments: Vec<([f64; 2], [f64; 2])> = points
        .windows(2)
        .map(|window| (window[0], window[1]))
        .collect();
    if closed && points.len() > 2 && distance(points[points.len() - 1], points[0]) > EPSILON_MM {
        segments.push((points[points.len() - 1], points[0]));
    }
    if segments.len() < 2 {
        return false;
    }

    // Check adjacent segments for 180-degree fold-backs / collapsed closed spikes.
    for pair in segments.windows(2) {
        if adjacent_segments_fold_back(pair[0], pair[1]) {
            return true;
        }
    }
    if closed && adjacent_segments_fold_back(segments[segments.len() - 1], segments[0]) {
        return true;
    }

    // Fast stack-only path for typical CAD polylines and hatch loops (avoid R-tree heap build).
    if segments.len() <= 24 {
        for left_index in 0..segments.len() {
            let a = segments[left_index];
            let a_min_x = a.0[0].min(a.1[0]) - EPSILON_MM;
            let a_max_x = a.0[0].max(a.1[0]) + EPSILON_MM;
            let a_min_y = a.0[1].min(a.1[1]) - EPSILON_MM;
            let a_max_y = a.0[1].max(a.1[1]) + EPSILON_MM;
            for (right_index, &b) in segments.iter().enumerate().skip(left_index + 1) {
                if segments_are_adjacent(left_index, right_index, segments.len(), closed) {
                    continue;
                }
                if b.0[0].max(b.1[0]) < a_min_x
                    || b.0[0].min(b.1[0]) > a_max_x
                    || b.0[1].max(b.1[1]) < a_min_y
                    || b.0[1].min(b.1[1]) > a_max_y
                {
                    continue;
                }
                if segments_intersect(a, b) {
                    return true;
                }
            }
        }
        return false;
    }

    use rstar::{
        RTree, RTreeObject,
        primitives::{GeomWithData, Rectangle},
    };
    let index = RTree::bulk_load(
        segments
            .iter()
            .enumerate()
            .map(|(i, (a, b))| {
                GeomWithData::new(
                    Rectangle::from_corners(
                        [a[0].min(b[0]) - EPSILON_MM, a[1].min(b[1]) - EPSILON_MM],
                        [a[0].max(b[0]) + EPSILON_MM, a[1].max(b[1]) + EPSILON_MM],
                    ),
                    i,
                )
            })
            .collect(),
    );
    for left in index.iter() {
        for right in index.locate_in_envelope_intersecting(left.envelope()) {
            let (left_index, right_index) = (left.data, right.data);
            if right_index <= left_index
                || segments_are_adjacent(left_index, right_index, segments.len(), closed)
            {
                continue;
            }
            if segments_intersect(segments[left_index], segments[right_index]) {
                return true;
            }
        }
    }
    false
}

fn segments_are_adjacent(left: usize, right: usize, len: usize, closed: bool) -> bool {
    right == left + 1 || (closed && left == 0 && right + 1 == len)
}

fn adjacent_segments_fold_back(first: ([f64; 2], [f64; 2]), second: ([f64; 2], [f64; 2])) -> bool {
    let eps_sq = EPSILON_MM * EPSILON_MM;
    // Shared seam must actually meet within EPSILON_MM.
    if point_dist_sq(first.1, second.0) > eps_sq {
        return false;
    }
    let u = [first.0[0] - first.1[0], first.0[1] - first.1[1]];
    let v = [second.1[0] - second.0[0], second.1[1] - second.0[1]];
    let len_u_sq = u[0] * u[0] + u[1] * u[1];
    let len_v_sq = v[0] * v[0] + v[1] * v[1];
    if len_u_sq <= eps_sq || len_v_sq <= eps_sq {
        return false;
    }
    (u[0] * v[0] + u[1] * v[1] > 0.0)
        && (point_to_segment_dist_sq(first.0, second) <= eps_sq
            || point_to_segment_dist_sq(second.1, first) <= eps_sq)
}

fn segments_intersect(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> bool {
    let d1 = direction(a.0, a.1, b.0);
    let d2 = direction(a.0, a.1, b.1);
    let d3 = direction(b.0, b.1, a.0);
    let d4 = direction(b.0, b.1, a.1);

    let strictly_crosses = ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0));
    if strictly_crosses {
        return true;
    }
    let eps_sq = EPSILON_MM * EPSILON_MM;
    point_to_segment_dist_sq(b.0, a) <= eps_sq
        || point_to_segment_dist_sq(b.1, a) <= eps_sq
        || point_to_segment_dist_sq(a.0, b) <= eps_sq
        || point_to_segment_dist_sq(a.1, b) <= eps_sq
}

fn point_dist_sq(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn point_to_segment_dist_sq(point: [f64; 2], segment: ([f64; 2], [f64; 2])) -> f64 {
    let vx = segment.1[0] - segment.0[0];
    let vy = segment.1[1] - segment.0[1];
    let len_sq = vx * vx + vy * vy;
    if len_sq <= f64::EPSILON {
        return point_dist_sq(point, segment.0);
    }
    let t = (((point[0] - segment.0[0]) * vx + (point[1] - segment.0[1]) * vy) / len_sq)
        .clamp(0.0, 1.0);
    point_dist_sq(point, [segment.0[0] + t * vx, segment.0[1] + t * vy])
}

fn direction(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    ((c[0] - a[0]) * (b[1] - a[1])) - ((b[0] - a[0]) * (c[1] - a[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spatial_intersection_matches_pairwise_reference() {
        let mut seed = 37_u64;
        for closed in [false, true] {
            for _ in 0..300 {
                let points: Vec<_> = (0..12)
                    .map(|_| {
                        let mut coordinate = || {
                            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                            ((seed >> 32) % 100) as f64
                        };
                        [coordinate(), coordinate()]
                    })
                    .collect();
                let mut segments: Vec<_> = points.windows(2).map(|p| (p[0], p[1])).collect();
                if closed && distance(points[0], *points.last().unwrap()) > EPSILON_MM {
                    segments.push((*points.last().unwrap(), points[0]));
                }
                let expected_adj = segments
                    .windows(2)
                    .any(|pair| adjacent_segments_fold_back(pair[0], pair[1]))
                    || (closed
                        && segments.len() >= 2
                        && adjacent_segments_fold_back(segments[segments.len() - 1], segments[0]));
                let expected = expected_adj
                    || (0..segments.len()).any(|a| {
                        ((a + 1)..segments.len()).any(|b| {
                            !segments_are_adjacent(a, b, segments.len(), closed)
                                && segments_intersect(segments[a], segments[b])
                        })
                    });
                assert_eq!(has_self_intersection(&points, closed), expected);
            }
        }
        // Collinear touching and near-touching must retain the existing tolerance.
        for gap in [0.0, EPSILON_MM / 2.0, EPSILON_MM * 2.0] {
            let points = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [5.0, gap]];
            assert_eq!(
                has_self_intersection(&points, false),
                segments_intersect((points[0], points[1]), (points[2], points[3]))
            );
        }
    }

    #[test]
    fn large_nonintersecting_boundary_uses_spatial_pruning() {
        let points: Vec<_> = (0..20_000)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / 20_000.0;
                [100_000.0 * angle.cos(), 100_000.0 * angle.sin()]
            })
            .collect();
        assert!(!has_self_intersection(&points, true));
    }

    #[test]
    fn explicitly_closed_polyline_seam_is_adjacent_not_an_intersection() {
        assert!(!has_self_intersection(
            &[
                [0.0, 0.0],
                [100.0, 0.0],
                [100.0, 100.0],
                [0.0, 100.0],
                [0.0, 0.0]
            ],
            true
        ));
        assert!(has_self_intersection(
            &[
                [0.0, 0.0],
                [100.0, 100.0],
                [0.0, 100.0],
                [100.0, 0.0],
                [0.0, 0.0]
            ],
            true
        ));
    }
    use sha2::{Digest, Sha256};
    use std::fs::{create_dir_all, write};
    use std::path::PathBuf;

    #[test]
    fn accepts_house_small_example() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/house-small");

        let report = check_project(root);

        assert_eq!(report.status, CheckStatus::Ok);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn reports_invalid_ndjson_as_whole_check_failure() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            "{\"schema_version\":\"0.3\"",
        )
        .expect("entities should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "format.invalid_ndjson");
        assert_eq!(report.diagnostics[0].line, Some(1));
    }

    #[test]
    fn reports_unknown_field_as_whole_check_failure() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[0.0,0.0],"p2":[910.0,0.0],"extra":true}"#,
        )
        .expect("entities should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "format.invalid_ndjson");
        assert_eq!(report.diagnostics[0].line, Some(1));
        assert_eq!(report.diagnostics[0].field.as_deref(), Some("extra"));
        assert!(
            report.diagnostics[0]
                .message
                .contains("unknown field `extra`")
        );
    }

    #[test]
    fn reports_reference_errors() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                line_entity("ent_01JZ0000000000000000000000", "missing"),
                text_entity("ent_01JZ0000000000000000000001", "missing_style", "0-1"),
                dimension_entity("ent_01JZ0000000000000000000002", "missing_dim", "0-1"),
                block_entity("ent_01JZ0000000000000000000003", "door_910", "0-1"),
            ]
            .join("\n"),
        )
        .expect("entities should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "reference.undefined_layer");
        assert_code(&report, "reference.undefined_text_style");
        assert_code(&report, "reference.undefined_dimension_style");
        assert_code(&report, "reference.undefined_block");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["schema_version"], cad_model::CURRENT_SCHEMA_VERSION);
        assert_eq!(json["status"], "error");
        let diagnostic = json["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|value| value["code"] == "reference.undefined_layer")
            .unwrap();
        assert_eq!(diagnostic["file"], "drawings/plan_1f/entities.ndjson");
        assert_eq!(diagnostic["line"], 1);
        assert_eq!(diagnostic["entity_id"], "ent_01JZ0000000000000000000000");
        assert_eq!(diagnostic["severity"], "error");
        assert_eq!(diagnostic["field"], "layer");
        assert!(!diagnostic["message"].as_str().unwrap().is_empty());
    }

    #[test]
    fn reports_duplicate_ids() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                line_entity("ent_01JZ0000000000000000000000", "0-1"),
                line_entity("ent_01JZ0000000000000000000000", "0-1"),
            ]
            .join("\n"),
        )
        .expect("entities should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "reference.duplicate_id");
    }

    #[test]
    fn reports_layer_definition_errors() {
        let temp = fixture_project();
        write(
            temp.path().join("rules/layers.toml"),
            "[layers.\"0-1\"]\nname = \"A-WALL\"\nvisible = true\nprintable = true\ncolor = \"missing\"\nline_type = \"missing\"\nline_width = 0.0\n",
        )
        .expect("layers should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "reference.undefined_color");
        assert_code(&report, "reference.undefined_line_type");
        assert_code(&report, "layer.invalid_line_width");
    }

    #[test]
    fn accepts_shallow_arc_sweeps_without_using_length_epsilon_as_degrees() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"arc","layer":"0-1","center":[0,-17000000],"radius":17000000,"start_deg":90,"end_deg":90.0005}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"arc","layer":"0-1","center":[0,-17000000],"radius":17000000,"start_deg":90.0005,"end_deg":90}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000002","type":"ellipse","layer":"0-1","center":[0,0],"radius_x":17000000,"radius_y":10000000,"rotation_deg":0,"start_deg":90,"end_deg":90.0005}"#,
            ].join("\n"),
        ).unwrap();
        let report = check_project(temp.path());
        assert_eq!(report.status, CheckStatus::Ok, "{report:?}");
    }

    #[test]
    fn rejects_arc_sweeps_over_one_turn_even_with_small_excess() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"arc","layer":"0-1","center":[0,0],"radius":100,"start_deg":0,"end_deg":360.0001}"#,
        ).unwrap();
        assert_code(&check_project(temp.path()), "geometry.invalid_arc");
    }

    #[test]
    fn reports_geometry_errors() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[0.0,0.0],"p2":[0.0,0.0]}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"arc","layer":"0-1","center":[0.0,0.0],"radius":0.0,"start_deg":0.0,"end_deg":0.0}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000002","type":"polyline","layer":"0-1","points":[[0.0,0.0],[0.5,0.0],[1.0,0.0]],"closed":false}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000003","type":"polyline","layer":"0-1","points":[[0.0,0.0],[1.0,1.0],[0.0,1.0],[1.0,0.0]],"closed":false}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000004","type":"polyline","layer":"0-1","points":[[0.0,0.0],[1.0,0.0],[1.0,1.0]],"closed":true}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000005","type":"polyline","layer":"0-1","points":[],"closed":false}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000006","type":"ellipse","layer":"0-1","center":[0.0,0.0],"radius_x":0.0,"radius_y":1.0,"rotation_deg":0.0,"start_deg":0.0,"end_deg":361.0}"#,
            ]
            .join("\n"),
        )
        .expect("entities should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "geometry.zero_length");
        assert_code(&report, "geometry.invalid_arc");
        assert_code(&report, "geometry.tiny_gap");
        assert_code(&report, "geometry.self_intersection");
        assert_code(&report, "geometry.open_closed_polyline");
        assert_code(&report, "geometry.invalid_bbox");
        assert_code(&report, "geometry.invalid_ellipse");
    }

    #[test]
    fn reports_annotation_on_non_printable_layer() {
        let temp = fixture_project();
        write(
            temp.path().join("rules/layers.toml"),
            "[layers.\"0-1\"]\nname = \"A-WALL\"\nvisible = true\nprintable = false\ncolor = \"jw_black\"\nline_type = \"solid\"\nline_width = 0.25\n",
        )
        .expect("layers should be writable");
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            text_entity("ent_01JZ0000000000000000000001", "note", "0-1"),
        )
        .expect("entities should be writable");

        let report = check_project(temp.path());

        assert_code(&report, "layer.non_print_annotation");
    }

    #[test]
    fn hatch_contract_and_jww_diagnostics_are_consistent() {
        for (pattern, fill, width, field) in [
            ("legacy", Some("jw_black"), 10.0, Some("pattern")),
            ("solid", None, 10.0, Some("fill")),
            ("parallel", Some("jw_black"), 10.0, None),
            ("cross", Some("jw_black"), 30_000.0, Some("scale")),
            ("solid", Some("jw_black"), 10.0, None),
        ] {
            let temp = fixture_project();
            let entity = serde_json::json!({
                "schema_version": "0.3", "id": "ent_01JZ0000000000000000000010",
                "type": "hatch", "layer": "0-1", "pattern": pattern,
                "fill": fill, "scale": 1.0, "angle_deg": 0.0,
                "loops": [[[0.0,0.0],[width,0.0],[width,10.0],[0.0,10.0]],
                          [[2.0,2.0],[4.0,2.0],[4.0,4.0],[2.0,4.0]]]
            });
            write(
                temp.path().join("drawings/plan_1f/entities.ndjson"),
                entity.to_string(),
            )
            .unwrap();
            let report =
                check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("plan_1f"));
            if let Some(field) = field {
                let diagnostic = report
                    .diagnostics
                    .iter()
                    .find(|d| d.code == "hatch.invalid")
                    .unwrap();
                assert_eq!(diagnostic.severity, Severity::Error);
                assert_eq!(diagnostic.field.as_deref(), Some(field));
                assert_eq!(
                    diagnostic.entity_id.as_deref(),
                    Some("ent_01JZ0000000000000000000010")
                );
            } else {
                assert!(report.is_ok(), "{report:?}");
                let expected = if pattern == "solid" {
                    "jww.hatch_loops_approximated"
                } else {
                    "jww.hatch_pattern_expanded"
                };
                assert_code(&report, expected);
                assert!(!report.diagnostics.iter().any(|d| d.code
                    == if pattern == "solid" {
                        "jww.hatch_pattern_expanded"
                    } else {
                        "jww.hatch_loops_approximated"
                    }));
            }
        }
    }

    #[test]
    fn jww_target_reports_approximations_as_warnings() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"polyline","layer":"0-1","points":[[0.0,0.0],[10.0,0.0],[10.0,10.0]],"closed":false}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000002","type":"text","layer":"0-1","style":"note","at":[0.0,0.0],"rotation_deg":0.0,"mirror_y":true,"value":"emoji 🚀"}"#,
            ]
            .join("\n"),
        )
        .expect("entities should be writable");

        let report = check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("plan_1f"));

        assert_eq!(report.status, CheckStatus::Ok);
        assert_code(&report, "jww.polyline_expanded");
        assert_code(&report, "jww.mirrored_text_approximated");
        assert_code(&report, "jww.unencodable_text_replaced");
        assert!(
            report
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code.starts_with("jww."))
                .all(|diagnostic| diagnostic.severity == Severity::Warning)
        );
    }

    #[test]
    fn jww_target_requires_drawing_for_multi_drawing_project() {
        let temp = fixture_project();
        let second = temp.path().join("drawings/second");
        create_dir_all(&second).expect("second drawing directory");
        write(
            second.join("layouts.toml"),
            "schema_version = \"0.3\"\nactive_layout = \"default\"\n\n[layouts.default]\nname = \"default\"\npaper = \"A3\"\norientation = \"portrait\"\nscale = \"1/100\"\norigin = [0.0, 0.0]\nmargins = [0.0, 0.0, 0.0, 0.0]\n",
        )
        .expect("second layouts");
        write(second.join("entities.ndjson"), "").expect("second entities");

        let report = check_project_for_target(temp.path(), CheckTarget::JwwV600, None);

        assert_eq!(report.status, CheckStatus::Error);
        assert_code(&report, "jww.drawing_required");
    }

    #[test]
    fn unchanged_preserved_source_skips_approximation_lint_and_exact_only_edit_blocks() {
        let temp = fixture_project();
        write_exact_preservation(temp.path(), "plan_1f");

        let unchanged =
            check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("plan_1f"));
        assert_eq!(unchanged.status, CheckStatus::Ok);
        assert!(
            unchanged
                .diagnostics
                .iter()
                .all(|diagnostic| !diagnostic.code.starts_with("jww."))
        );

        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            line_entity("ent_01JZ0000000000000000000000", "0-1").replace("910.0", "920.0"),
        )
        .expect("direct source edit");
        let edited = check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("plan_1f"));
        assert_eq!(edited.status, CheckStatus::Error);
        assert_code(&edited, "jww.exact_only_source_changed");
    }

    #[test]
    fn unchanged_preserved_source_validates_hashes_and_drawing() {
        let temp = fixture_project();
        write_exact_preservation(temp.path(), "plan_1f");

        let mismatch = check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("missing"));
        assert_code(&mismatch, "jww.preservation_drawing_mismatch");

        write(
            temp.path().join(cad_model::JWW_ORIGINAL_RELATIVE_PATH),
            b"tampered",
        )
        .expect("tampered original");
        let tampered = check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("plan_1f"));
        assert_code(&tampered, "format.invalid_jww_preservation");
    }

    #[test]
    fn jww_target_reports_block_entity_approximations() {
        let temp = fixture_project();
        let block = temp.path().join("blocks/fixture");
        create_dir_all(&block).expect("block directory");
        write(
            block.join("definition.toml"),
            "schema_version = \"0.3\"\nname = \"fixture\"\nbase_point = [0.0, 0.0]\n",
        )
        .expect("block definition");
        write(
            block.join("entities.ndjson"),
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000099","type":"text","layer":"0-1","style":"note","at":[0.0,0.0],"rotation_deg":0.0,"mirror_y":true,"value":"emoji 🚀"}"#,
        )
        .expect("block entities");

        let report = check_project_for_target(temp.path(), CheckTarget::JwwV600, Some("plan_1f"));
        let diagnostic = report
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "jww.unencodable_text_replaced")
            .expect("block text warning");
        assert_eq!(diagnostic.file, "blocks/fixture/entities.ndjson");
        assert_eq!(diagnostic.line, Some(1));
        assert_eq!(
            diagnostic.entity_id.as_deref(),
            Some("ent_01JZ0000000000000000000099")
        );
        assert_code(&report, "jww.mirrored_text_approximated");
    }

    fn assert_code(report: &CheckReport, code: &str) {
        assert!(
            report
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code),
            "missing diagnostic code {code}; diagnostics: {:#?}",
            report.diagnostics
        );
    }

    fn write_exact_preservation(root: &Path, drawing_name: &str) {
        let original = b"verified original";
        let interop = root.join("interop/jww");
        create_dir_all(&interop).expect("interop directory");
        write(interop.join("original.jww"), original).expect("original JWW");
        let manifest = cad_model::JwwPreservationManifest {
            schema_version: "0.1".to_owned(),
            state: cad_model::JwwCompatibilityState::PreservedReadOnly,
            jww_version: Some(600),
            drawing_name: drawing_name.to_owned(),
            original_relative_path: cad_model::JWW_ORIGINAL_RELATIVE_PATH.to_owned(),
            original_blake3: blake3::hash(original).to_hex().to_string(),
            original_sha256: format!("{:x}", Sha256::digest(original)),
            reason: Some("unknown class".to_owned()),
            source_revisions: cad_model::jww_relevant_source_manifest(root)
                .expect("source manifest"),
            edit_capability: cad_model::JwwEditCapability::ExactOnly,
            records_relative_path: None,
            records_blake3: None,
            records_sha256: None,
        };
        write(
            interop.join("preservation.toml"),
            toml::to_string_pretty(&manifest).expect("manifest TOML"),
        )
        .expect("preservation manifest");
    }

    fn fixture_project() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        create_dir_all(temp.path().join("rules")).expect("rules dir should be created");
        create_dir_all(temp.path().join("drawings/plan_1f"))
            .expect("drawing dir should be created");

        write(
            temp.path().join("cad.project.toml"),
            "schema_version = \"0.3\"\nname = \"fixture\"\n",
        )
        .expect("project TOML should be writable");
        write(
            temp.path().join("rules/layers.toml"),
            "[layers.\"0-1\"]\nname = \"A-WALL\"\nvisible = true\nprintable = true\ncolor = \"jw_black\"\nline_type = \"solid\"\nline_width = 0.25\n",
        )
        .expect("layers TOML should be writable");
        write(
            temp.path().join("rules/styles.toml"),
            "[colors.jw_black]\nrgb = \"#000000\"\nprint_width = 0.25\n\n[line_types.solid]\ndash = []\n\n[text_styles.note]\nfont_family = \"Hiragino Sans\"\nheight = 250\nwidth = 125\nspacing = 0\nalign = \"left\"\n\n[dimension_styles.dim_100]\ntext_style = \"note\"\narrow_size = 120\nextension_gap = 40\nprecision = 0\nunit = \"mm\"\n",
        )
        .expect("styles TOML should be writable");
        write(
            temp.path().join("drawings/plan_1f/layouts.toml"),
            "schema_version = \"0.3\"\nactive_layout = \"default\"\n\n[layouts.default]\nname = \"default\"\npaper = \"A3\"\norientation = \"landscape\"\nscale = \"1/100\"\norigin = [0.0, 0.0]\nmargins = [0.0, 0.0, 0.0, 0.0]\n",
        )
        .expect("layouts TOML should be writable");
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            line_entity("ent_01JZ0000000000000000000000", "0-1"),
        )
        .expect("entities NDJSON should be writable");

        temp
    }

    fn line_entity(id: &str, layer: &str) -> String {
        format!(
            r#"{{"schema_version":"0.3","id":"{id}","type":"line","layer":"{layer}","p1":[0.0,0.0],"p2":[910.0,0.0]}}"#
        )
    }

    fn text_entity(id: &str, style: &str, layer: &str) -> String {
        format!(
            r#"{{"schema_version":"0.3","id":"{id}","type":"text","layer":"{layer}","style":"{style}","at":[0.0,0.0],"rotation_deg":0.0,"value":"note"}}"#
        )
    }

    fn dimension_entity(id: &str, style: &str, layer: &str) -> String {
        format!(
            r#"{{"schema_version":"0.3","id":"{id}","type":"dimension","layer":"{layer}","style":"{style}","p1":[0.0,0.0],"p2":[1.0,0.0],"offset":100.0,"value":null}}"#
        )
    }

    fn block_entity(id: &str, block: &str, layer: &str) -> String {
        format!(
            r#"{{"schema_version":"0.3","id":"{id}","type":"block_ref","layer":"{layer}","block":"{block}","at":[0.0,0.0],"rotation_deg":0.0,"scale":1.0}}"#
        )
    }

    use proptest::prelude::*;

    fn rotate_translate(point: [f64; 2], angle_rad: f64, shift: [f64; 2]) -> [f64; 2] {
        let (s, c) = angle_rad.sin_cos();
        [
            point[0] * c - point[1] * s + shift[0],
            point[0] * s + point[1] * c + shift[1],
        ]
    }

    /// Independent Euclidean minimum distance between two closed segments `s1 = (a, b)`
    /// and `s2 = (c, d)`, computed directly via parametric 2x2 intersection + endpoint projections
    /// without calling any production predicate under test.
    fn independent_segment_distance(s1: ([f64; 2], [f64; 2]), s2: ([f64; 2], [f64; 2])) -> f64 {
        let (a, b) = s1;
        let (c, d) = s2;
        let u = [b[0] - a[0], b[1] - a[1]];
        let v = [d[0] - c[0], d[1] - c[1]];
        let w = [c[0] - a[0], c[1] - a[1]];
        let denom = u[0] * v[1] - u[1] * v[0];
        if denom.abs() > 1e-12 {
            let t = (w[0] * v[1] - w[1] * v[0]) / denom;
            let s = (w[0] * u[1] - w[1] * u[0]) / denom;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
                return 0.0;
            }
        }
        let pt_seg = |p: [f64; 2], p0: [f64; 2], p1: [f64; 2]| -> f64 {
            let dx = p1[0] - p0[0];
            let dy = p1[1] - p0[1];
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0.0 {
                0.0
            } else {
                (((p[0] - p0[0]) * dx + (p[1] - p0[1]) * dy) / len2).clamp(0.0, 1.0)
            };
            let qx = p0[0] + t * dx;
            let qy = p0[1] + t * dy;
            (p[0] - qx).hypot(p[1] - qy)
        };
        pt_seg(a, c, d)
            .min(pt_seg(b, c, d))
            .min(pt_seg(c, a, b))
            .min(pt_seg(d, a, b))
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            failure_persistence: None,
            ..ProptestConfig::with_cases(96)
        })]

        #[test]
        fn prop_spatial_and_stack_self_intersection_match_pairwise_oracle(
            coords in proptest::collection::vec((-5000.0_f64..5000.0, -5000.0_f64..5000.0), 3..36),
            scale in prop_oneof![Just(0.01_f64), Just(1.0_f64), Just(100.0_f64)],
            closed in any::<bool>(),
        ) {
            let points: Vec<[f64; 2]> = coords
                .into_iter()
                .map(|(x, y)| [x * scale, y * scale])
                .collect();
            let mut segments: Vec<_> = points.windows(2).map(|w| (w[0], w[1])).collect();
            if closed && points.len() > 2 && distance(points[points.len() - 1], points[0]) > EPSILON_MM {
                segments.push((points[points.len() - 1], points[0]));
            }
            let expected_adj = segments
                .windows(2)
                .any(|pair| adjacent_segments_fold_back(pair[0], pair[1]))
                || (closed
                    && segments.len() >= 2
                    && adjacent_segments_fold_back(segments[segments.len() - 1], segments[0]));
            let expected_non_adj = (0..segments.len()).any(|i| {
                ((i + 1)..segments.len()).any(|j| {
                    !segments_are_adjacent(i, j, segments.len(), closed)
                        && segments_intersect(segments[i], segments[j])
                })
            });
            prop_assert_eq!(has_self_intersection(&points, closed), expected_adj || expected_non_adj);
        }

        #[test]
        fn prop_segment_intersection_is_symmetric_and_rigid_motion_invariant(
            ax in -1000.0_f64..1000.0,
            ay in -1000.0_f64..1000.0,
            bx in -1000.0_f64..1000.0,
            by in -1000.0_f64..1000.0,
            cx in -1000.0_f64..1000.0,
            cy in -1000.0_f64..1000.0,
            dx in -1000.0_f64..1000.0,
            dy in -1000.0_f64..1000.0,
            angle_deg in -180.0_f64..180.0,
            tx in -10_000.0_f64..10_000.0,
            ty in -10_000.0_f64..10_000.0,
        ) {
            let s1 = ([ax, ay], [bx, by]);
            let s2 = ([cx, cy], [dx, dy]);
            // Symmetry & orientation reversal invariants
            prop_assert_eq!(segments_intersect(s1, s2), segments_intersect(s2, s1));
            prop_assert_eq!(segments_intersect(s1, s2), segments_intersect((s1.1, s1.0), s2));
            prop_assert_eq!(segments_intersect(s1, s2), segments_intersect(s1, (s2.1, s2.0)));

            // Independent Euclidean distance oracle agreement & rigid motion isometry invariance
            // away from the floating-point tolerance boundary
            let exact_dist = independent_segment_distance(s1, s2);
            if (exact_dist - EPSILON_MM).abs() > 1e-6 {
                prop_assert_eq!(segments_intersect(s1, s2), exact_dist <= EPSILON_MM);
                let rad = angle_deg.to_radians();
                let shift = [tx, ty];
                let r1 = (
                    rotate_translate(s1.0, rad, shift),
                    rotate_translate(s1.1, rad, shift),
                );
                let r2 = (
                    rotate_translate(s2.0, rad, shift),
                    rotate_translate(s2.1, rad, shift),
                );
                prop_assert_eq!(segments_intersect(s1, s2), segments_intersect(r1, r2));
            }
        }

        #[test]
        fn prop_counterexamples_1_2_3_never_escape_checker(
            half_span in 0.005_f64..5000.0,
            wall_len in 5.0_f64..10_000.0,
            fold_ratio in 0.05_f64..0.95,
            quad_w in 10.0_f64..5000.0,
            quad_h1 in 10.0_f64..5000.0,
            quad_h2 in 10.0_f64..5000.0,
        ) {
            let temp = fixture_project();
            // Counterexample 1: Micro-to-macro perpendicular crossing bowtie hatch loop
            let bowtie_hatch = serde_json::json!({
                "schema_version": "0.3",
                "id": "ent_01JZ0000000000000000000101",
                "type": "hatch",
                "layer": "0-1",
                "pattern": "solid",
                "fill": "jw_black",
                "angle_deg": 0.0,
                "scale": 1.0,
                "loops": [[
                    [-half_span, 0.0],
                    [half_span, 0.0],
                    [0.0, half_span],
                    [0.0, -half_span]
                ]]
            });
            // Counterexample 2a: 2-segment closed spike [A, B, A]
            let closed_spike = serde_json::json!({
                "schema_version": "0.3",
                "id": "ent_01JZ0000000000000000000102",
                "type": "polyline",
                "layer": "0-1",
                "points": [[0.0, 0.0], [wall_len, 0.0], [0.0, 0.0]],
                "closed": true
            });
            // Counterexample 2b: 180-degree adjacent fold-back inside closed polygon
            let folded_poly = serde_json::json!({
                "schema_version": "0.3",
                "id": "ent_01JZ0000000000000000000103",
                "type": "polyline",
                "layer": "0-1",
                "points": [
                    [0.0, 0.0],
                    [wall_len, 0.0],
                    [wall_len * fold_ratio, 0.0],
                    [wall_len * fold_ratio, wall_len],
                    [0.0, wall_len],
                    [0.0, 0.0]
                ],
                "closed": true
            });
            // Counterexample 3: Asymmetric crossing 4-point solid vs JWW 4-point triangle
            let crossing_solid = serde_json::json!({
                "schema_version": "0.3",
                "id": "ent_01JZ0000000000000000000104",
                "type": "solid",
                "layer": "0-1",
                "points": [[0.0, 0.0], [quad_w, quad_h1], [quad_w, 0.0], [0.0, quad_h2]],
                "fill": "jw_black"
            });
            let valid_jww_triangle_solid = serde_json::json!({
                "schema_version": "0.3",
                "id": "ent_01JZ0000000000000000000105",
                "type": "solid",
                "layer": "0-1",
                "points": [[0.0, 0.0], [quad_w, 0.0], [quad_w, quad_h1], [quad_w, quad_h1]],
                "fill": "jw_black"
            });
            write(
                temp.path().join("drawings/plan_1f/entities.ndjson"),
                [
                    bowtie_hatch.to_string(),
                    closed_spike.to_string(),
                    folded_poly.to_string(),
                    crossing_solid.to_string(),
                    valid_jww_triangle_solid.to_string(),
                ]
                .join("\n"),
            )
            .unwrap();
            let report = check_project(temp.path());
            let has_diag = |id: &str, code: &str| {
                report.diagnostics.iter().any(|d| {
                    d.entity_id.as_deref() == Some(id) && d.code == code
                })
            };
            prop_assert!(has_diag("ent_01JZ0000000000000000000101", "geometry.hatch_self_intersection"));
            prop_assert!(has_diag("ent_01JZ0000000000000000000102", "geometry.self_intersection"));
            prop_assert!(has_diag("ent_01JZ0000000000000000000103", "geometry.self_intersection"));
            prop_assert!(has_diag("ent_01JZ0000000000000000000104", "geometry.degenerate_solid"));
            prop_assert!(!report.diagnostics.iter().any(|d| d.entity_id.as_deref() == Some("ent_01JZ0000000000000000000105")));
        }
    }
}
