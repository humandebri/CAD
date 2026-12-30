//! apps/viewer/src-tauri: desktop bridge for local CAD review artifacts.
//! The webview calls Rust commands; Rust calls CAD crates directly and uses Git only to read HEAD.

mod ai_context;
use ai_context::*;
mod head_snapshot;
mod project_watch;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{Emitter, Manager, Runtime, State};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use ulid::Ulid;

use head_snapshot::HeadSnapshotCache;
use project_watch::{PROJECT_WATCH_DEBOUNCE_MS, ProjectWatcher, create_project_watcher};

const PROJECT_WATCH_EVENT: &str = "cad-project-watch";
#[derive(Default)]
struct ProjectWatchManager {
    current: Mutex<Option<ProjectWatcher>>,
}

#[derive(Default)]
struct LayerRulesUpdateManager {
    update: Mutex<()>,
}

#[derive(Default)]
struct DrawingEditManager {
    update: Mutex<()>,
}

#[derive(Default)]
struct SnapCacheManager {
    cache: Mutex<Option<SnapCache>>,
}

struct SnapCache {
    project_path: String,
    drawing: String,
    revision: String,
    layers_revision: String,
    index: Arc<cad_edit::SnapIndex>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectState {
    project_path: String,
    project_name: String,
    drawings: Vec<String>,
    is_git_project: bool,
    editable: bool,
    read_only_reason: Option<String>,
    import_warning_count: Option<usize>,
    jww_compatibility_state: Option<cad_model::JwwCompatibilityState>,
    jww_compatibility_reason: Option<String>,
    jww_edit_capability: Option<cad_model::JwwEditCapability>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProjectWatchState {
    project_path: String,
    status: String,
    debounce_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProjectWatchEventKind {
    Changed,
    Error,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProjectWatchEvent {
    kind: ProjectWatchEventKind,
    project_path: String,
    paths: Vec<String>,
    message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentRecord {
    #[serde(default = "default_schema_version")]
    schema_version: String,
    id: String,
    drawing: String,
    #[serde(default)]
    anchor: Option<CommentAnchor>,
    #[serde(default)]
    entity_ids: Vec<String>,
    text: String,
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<cad_model::CommentBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding_state: Option<cad_model::CommentBindingState>,
    #[serde(flatten)]
    extra: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentAnchor {
    x: f64,
    y: f64,
}

fn default_schema_version() -> String {
    cad_model::CURRENT_SCHEMA_VERSION.to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentCreateRequest {
    pub drawing: String,
    pub expected_revision: String,
    #[serde(default)]
    pub expected_drawing_revision: Option<String>,
    pub entity_id: String,
    pub anchor: CommentAnchor,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentStatusRequest {
    pub drawing: String,
    pub expected_revision: String,
    pub comment_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentMutationResult {
    pub drawing: String,
    pub revision: String,
    pub comments: Vec<CommentRecord>,
    pub history_id: Option<String>,
    pub changed_files: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ReviewArtifacts {
    project_name: String,
    drawing_names: Vec<String>,
    current_drawing: String,
    sheet_svg: String,
    diff_svg: Option<String>,
    check: cad_check::CheckReport,
    diff: Option<cad_diff::DiffReport>,
    comments: Vec<CommentRecord>,
    comments_revision: String,
    diff_unavailable: Option<String>,
    layers: LayerWorkspaceState,
    editor: cad_edit::EditorDrawingState,
    blocks: Vec<BlockWorkspaceState>,
    layouts: Vec<LayoutWorkspaceState>,
    comparison: Option<GitComparisonIdentity>,
}

#[derive(Debug, Serialize)]
struct GitComparisonIdentity {
    base: cad_git::SnapshotIdentity,
    head: cad_git::SnapshotIdentity,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BlockWorkspaceState {
    id: String,
    name: String,
    entity_count: usize,
    revision: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LayoutWorkspaceState {
    id: String,
    paper: String,
    orientation: cad_model::SheetOrientation,
    scale: String,
    origin: cad_model::Point,
    margins: [f64; 4],
    plot_area: Option<[f64; 4]>,
    viewports: Vec<cad_model::LayoutViewport>,
    active: bool,
    revision: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LayerWorkspaceState {
    revision: String,
    active_layer: Option<String>,
    groups: Vec<LayerWorkspaceGroup>,
    layers: Vec<LayerWorkspaceLayer>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LayerWorkspaceGroup {
    id: String,
    name: String,
    order: u16,
    scale_denominator: f64,
    visible: bool,
    locked: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LayerWorkspaceLayer {
    id: String,
    name: String,
    group: Option<String>,
    order: u16,
    visible: bool,
    locked: bool,
    printable: bool,
    used_entity_count: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayerRulesPatch {
    #[serde(default)]
    drawing: Option<String>,
    expected_revision: String,
    #[serde(default)]
    layers: Vec<LayerPatch>,
    #[serde(default)]
    groups: Vec<LayerGroupPatch>,
    active_layer: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayerMutationResult {
    state: LayerWorkspaceState,
    history_id: Option<String>,
    changed_files: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayerPatch {
    id: String,
    visible: Option<bool>,
    locked: Option<bool>,
    printable: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayerGroupPatch {
    id: String,
    visible: Option<bool>,
    locked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiContextStatus {
    Ready,
    NoEntitySelected,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiContextState {
    status: AiContextStatus,
    json_path: Option<String>,
    markdown_path: Option<String>,
    message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AiContext {
    schema_version: String,
    project_path: String,
    project_name: String,
    drawing: String,
    view_mode: String,
    selected_entity_id: String,
    source: AiContextSource,
    entity: serde_json::Value,
    bbox: Option<AiContextBBox>,
    check_diagnostics: Vec<cad_check::CheckDiagnostic>,
    diff_changes: Vec<cad_diff::DiffChange>,
    diff_warnings: Vec<cad_diff::DiffWarning>,
    comments: Vec<CommentRecord>,
    generated_at: String,
}

#[derive(Debug, Serialize)]
pub struct AiContextSource {
    path: String,
    line: usize,
    raw: String,
}

#[derive(Debug, Serialize)]
pub struct AiContextBBox {
    min: [f64; 2],
    max: [f64; 2],
}

#[tauri::command]
fn open_project(project_path: String) -> Result<ProjectState, String> {
    open_project_state(Path::new(&project_path))
}

#[tauri::command]
fn create_project(request: cad_edit::ProjectTemplateRequest) -> Result<ProjectState, String> {
    let result = cad_edit::create_project(&request)
        .map_err(|error| format!("failed to create project: {error}"))?;
    open_project_state(Path::new(&result.project_path))
}

#[tauri::command]
fn add_drawing(
    request: cad_edit::DrawingTemplateRequest,
) -> Result<cad_edit::ProjectMutationResult, String> {
    cad_edit::add_drawing(&request).map_err(|error| format!("failed to add drawing: {error}"))
}

#[tauri::command]
fn duplicate_drawing(
    request: cad_edit::DuplicateDrawingRequest,
) -> Result<cad_edit::ProjectMutationResult, String> {
    cad_edit::duplicate_drawing(&request)
        .map_err(|error| format!("failed to duplicate drawing: {error}"))
}

#[tauri::command]
fn run_review(
    head_cache: State<'_, HeadSnapshotCache>,
    project_path: String,
    drawing_name: Option<String>,
    base_revision: Option<String>,
    head_revision: Option<String>,
) -> Result<ReviewArtifacts, String> {
    let mut artifacts = run_review_for_drawing_with_cache(
        Path::new(&project_path),
        drawing_name.as_deref(),
        &head_cache,
    )?;
    if base_revision.is_some() || head_revision.is_some() {
        let result = compare_git_revisions(
            Path::new(&project_path),
            &artifacts.current_drawing,
            base_revision.as_deref().unwrap_or("HEAD"),
            head_revision.as_deref().unwrap_or("worktree"),
        );
        match result {
            Ok((diff, svg, identity)) => {
                artifacts.diff = Some(diff);
                artifacts.diff_svg = Some(svg);
                artifacts.diff_unavailable = None;
                artifacts.comparison = Some(identity);
            }
            Err(message) => {
                artifacts.diff = None;
                artifacts.diff_svg = None;
                artifacts.diff_unavailable = Some(message);
            }
        }
    }
    Ok(artifacts)
}

fn compare_git_revisions(
    project: &Path,
    drawing: &str,
    base: &str,
    head: &str,
) -> Result<(cad_diff::DiffReport, String, GitComparisonIdentity), String> {
    let base = cad_git::snapshot(project, &cad_git::Revision::parse(base))
        .map_err(|error| error.to_string())?;
    let head = cad_git::snapshot(project, &cad_git::Revision::parse(head))
        .map_err(|error| error.to_string())?;
    for snapshot in [&base, &head] {
        if !cad_check::check_loaded_project(&snapshot.source).is_ok() {
            return Err(format!(
                "{} snapshot failed CAD validation",
                snapshot.identity.revision
            ));
        }
    }
    if !base
        .source
        .drawings
        .iter()
        .chain(&head.source.drawings)
        .any(|candidate| candidate.name == drawing)
    {
        return Err(format!("drawing {drawing:?} is absent from both revisions"));
    }
    let report = cad_diff::diff_selected_drawing(&base.source, &head.source, Some(drawing));
    let svg = cad_diff::render_diff_svg(&base.source, &head.source, &report);
    Ok((
        report,
        svg,
        GitComparisonIdentity {
            base: base.identity,
            head: head.identity,
        },
    ))
}

#[tauri::command]
fn preview_drawing_edit(
    project_path: String,
    request: cad_edit::DrawingEditRequest,
) -> Result<serde_json::Value, String> {
    ensure_jww_source_editable(Path::new(&project_path))?;
    ensure_jww_drawing_edit_compatible(Path::new(&project_path), &request)?;
    let preview = cad_edit::preview_edit(Path::new(&project_path), &request)
        .map_err(|error| error.to_string())?;
    let mut project = cad_model::load_project(&project_path).map_err(|error| error.to_string())?;
    let drawing = project
        .drawings
        .iter_mut()
        .find(|drawing| drawing.name == request.drawing)
        .ok_or_else(|| "drawing not found".to_owned())?;
    drawing.entities = preview
        .entities
        .iter()
        .enumerate()
        .map(|(index, entity)| {
            serde_json::from_value(entity.clone()).map(|entity| cad_model::EntityRecord {
                line: index + 1,
                entity,
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut value = serde_json::to_value(&preview).map_err(|error| error.to_string())?;
    match cad_render_svg::render_drawing_svg(&project, &request.drawing) {
        Ok(svg) => value["svg"] = serde_json::Value::String(svg),
        Err(error) => {
            value["svg"] = serde_json::Value::String(String::new());
            if let Some(warnings) = value["warnings"].as_array_mut() {
                warnings.push(serde_json::Value::String(error.to_string()));
            }
        }
    }
    if cad_model::source_manifest(&project_path).map_err(|error| error.to_string())?
        != preview.source_files
    {
        return Err("revision_conflict: project changed while rendering the preview".to_owned());
    }
    Ok(value)
}

#[tauri::command]
fn load_entity_blame(
    project_path: String,
    entity_id: String,
    revision: String,
    limit: usize,
) -> Result<cad_git::blame::EntityBlameReport, String> {
    cad_git::blame::entity_blame(Path::new(&project_path), &entity_id, &revision, limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn load_entity_history(
    project_path: String,
    entity_id: String,
    revision: String,
    limit: usize,
) -> Result<cad_git::history::EntityHistoryReport, String> {
    cad_git::history::entity_history(Path::new(&project_path), &entity_id, &revision, limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn preview_git_stage(
    project_path: String,
    drawing: String,
    entity_ids: Vec<String>,
) -> Result<serde_json::Value, String> {
    let plan = cad_git::stage::plan(Path::new(&project_path), &drawing, &entity_ids)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"report":plan.report,"svg":plan.preview_svg}))
}
#[tauri::command]
fn apply_git_stage(
    project_path: String,
    drawing: String,
    entity_ids: Vec<String>,
    expected_plan: String,
) -> Result<cad_git::stage::StageReport, String> {
    let mut plan = cad_git::stage::plan(Path::new(&project_path), &drawing, &entity_ids)
        .map_err(|e| e.to_string())?;
    cad_git::stage::apply(&mut plan, &expected_plan).map_err(|e| e.to_string())?;
    Ok(plan.report)
}

#[tauri::command]
fn preview_git_merge(
    project_path: String,
    drawing: String,
    base: String,
    theirs: String,
) -> Result<serde_json::Value, String> {
    let plan = cad_git::merge_apply::plan(Path::new(&project_path), &drawing, &base, &theirs)
        .map_err(|error| error.to_string())?;
    Ok(serde_json::json!({"report":plan.report,"svg":plan.preview_svg}))
}
#[tauri::command]
fn apply_git_merge(
    project_path: String,
    drawing: String,
    base: String,
    theirs: String,
    expected_plan: String,
) -> Result<cad_git::merge_apply::MergeApplyReport, String> {
    ensure_jww_source_editable(Path::new(&project_path))?;
    let mut plan = cad_git::merge_apply::plan(Path::new(&project_path), &drawing, &base, &theirs)
        .map_err(|error| error.to_string())?;
    cad_git::merge_apply::apply(&mut plan, &expected_plan).map_err(|error| error.to_string())?;
    Ok(plan.report)
}

#[tauri::command]
fn preview_git_commit(
    project_path: String,
    message: String,
) -> Result<cad_git::commit::CommitReport, String> {
    cad_git::commit::plan(Path::new(&project_path), &message)
        .map(|plan| plan.report)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_cad_entities(
    project_path: String,
    drawing: String,
    entity_ids: Vec<String>,
    base_point: cad_model::Point,
    dimensions: cad_toolkit::clipboard::DimensionCopyPolicy,
) -> Result<cad_toolkit::clipboard::ClipboardDocument, String> {
    cad_toolkit::clipboard::capture(
        Path::new(&project_path),
        &drawing,
        &entity_ids,
        base_point,
        dimensions,
    )
    .map_err(|error| error.to_string())
}
#[tauri::command]
fn preview_cad_paste(
    project_path: String,
    document: cad_toolkit::clipboard::ClipboardDocument,
    request: cad_toolkit::clipboard::PasteRequest,
) -> Result<serde_json::Value, String> {
    let plan = cad_toolkit::clipboard::plan(Path::new(&project_path), &document, &request)
        .map_err(|error| error.to_string())?;
    Ok(serde_json::json!({"report":plan.report,"svg":plan.preview_svg}))
}
#[tauri::command]
fn apply_cad_paste(
    project_path: String,
    document: cad_toolkit::clipboard::ClipboardDocument,
    request: cad_toolkit::clipboard::PasteRequest,
    expected_plan: String,
) -> Result<cad_toolkit::clipboard::PasteReport, String> {
    let mut plan = cad_toolkit::clipboard::plan(Path::new(&project_path), &document, &request)
        .map_err(|error| error.to_string())?;
    cad_toolkit::clipboard::apply(&mut plan, &expected_plan).map_err(|error| error.to_string())?;
    Ok(plan.report)
}
#[tauri::command]
fn save_cad_part(
    project_path: String,
    path: String,
    document: cad_toolkit::clipboard::ClipboardDocument,
) -> Result<(), String> {
    let bytes =
        cad_toolkit::clipboard::serialize_document(&document).map_err(|error| error.to_string())?;
    let path = cad_exchange::files::new_artifact_path(Path::new(&project_path), Path::new(&path))
        .map_err(|error| error.to_string())?;
    cad_edit::atomic_publish(&path, &bytes, false).map_err(|error| error.to_string())
}
#[tauri::command]
fn load_cad_part(path: String) -> Result<cad_toolkit::clipboard::ClipboardDocument, String> {
    cad_toolkit::clipboard::read_document(Path::new(&path)).map_err(|error| error.to_string())
}
#[tauri::command]
fn load_jws_part(
    path: String,
    coordinate_scale: f64,
) -> Result<cad_toolkit::clipboard_jws::JwsClipboard, String> {
    cad_toolkit::clipboard_jws::read(Path::new(&path), coordinate_scale)
        .map_err(|error| error.to_string())
}
#[tauri::command]
fn list_cad_part_library(
    request: cad_toolkit::part_library::LibraryRequest,
) -> Result<cad_toolkit::part_library::LibraryReport, String> {
    cad_toolkit::part_library::list(&request).map_err(|error| error.to_string())
}
#[tauri::command]
fn load_cad_library_part(
    path: String,
    expected_blake3: String,
    coordinate_scale: Option<f64>,
) -> Result<cad_toolkit::part_library::LoadedPart, String> {
    cad_toolkit::part_library::load(Path::new(&path), &expected_blake3, coordinate_scale)
        .map_err(|error| error.to_string())
}
#[tauri::command]
fn apply_git_commit(
    project_path: String,
    message: String,
    expected_plan: String,
    without_hooks: bool,
) -> Result<cad_git::commit::CommitReport, String> {
    if !without_hooks {
        return Err(
            "Reviewed commit requires acknowledging that Git hooks and signing are not run".into(),
        );
    }
    let mut plan =
        cad_git::commit::plan(Path::new(&project_path), &message).map_err(|e| e.to_string())?;
    cad_git::commit::apply(&mut plan, &expected_plan).map_err(|e| e.to_string())?;
    Ok(plan.report)
}

#[tauri::command]
fn generate_drafting_edit(
    project_path: String,
    drawing: String,
    expected_revision: String,
    request: cad_toolkit::drafting::GeneratorRequest,
) -> Result<serde_json::Value, String> {
    let mut result = generate_checked_edit(
        project_path,
        drawing,
        expected_revision,
        |source, drawing| cad_toolkit::drafting::generate(source, drawing, &request),
    )?;
    if !result["analysis_report"].is_null() {
        result["analysis_report"]["generator_request"] =
            serde_json::to_value(&request).map_err(|error| error.to_string())?;
    }
    Ok(result)
}
#[tauri::command]
fn preview_sheet_viewports(
    project_path: String,
    drawing: String,
    layout: String,
    viewports: Vec<cad_model::LayoutViewport>,
) -> Result<serde_json::Value, String> {
    ensure_jww_source_editable(Path::new(&project_path))?;
    let plan = cad_toolkit::sheet::plan(Path::new(&project_path), &drawing, &layout, viewports)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"report":plan.report,"svg":plan.svg}))
}
#[tauri::command]
fn apply_sheet_viewports(
    project_path: String,
    drawing: String,
    layout: String,
    viewports: Vec<cad_model::LayoutViewport>,
    expected_plan: String,
) -> Result<cad_toolkit::sheet::Report, String> {
    ensure_jww_source_editable(Path::new(&project_path))?;
    let plan = cad_toolkit::sheet::plan(Path::new(&project_path), &drawing, &layout, viewports)
        .map_err(|e| e.to_string())?;
    cad_toolkit::sheet::apply(&plan, &expected_plan).map_err(|e| e.to_string())?;
    Ok(plan.report)
}
#[cfg(feature = "massing")]
#[tauri::command]
fn save_massing_analysis_report(
    project_path: String,
    path: String,
    report: serde_json::Value,
) -> Result<(), String> {
    if report["schema_version"] != "cad-massing-review/1" {
        return Err("Invalid massing review report schema".into());
    }
    let saved: cad_toolkit::massing::Report =
        serde_json::from_value(report["analysis"].clone()).map_err(|error| error.to_string())?;
    let recalculated =
        cad_toolkit::massing::analyze(&saved.conditions).map_err(|error| error.to_string())?;
    if serde_json::to_value(recalculated).map_err(|error| error.to_string())?
        != serde_json::to_value(saved).map_err(|error| error.to_string())?
    {
        return Err("Massing report results do not match its saved conditions".into());
    }
    let bytes = serde_json::to_vec_pretty(&report).map_err(|error| error.to_string())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Massing report exceeds 4 MiB".into());
    }
    let path = cad_exchange::files::new_artifact_path(Path::new(&project_path), Path::new(&path))
        .map_err(|error| error.to_string())?;
    cad_edit::atomic_publish(&path, &bytes, false).map_err(|error| error.to_string())
}

#[tauri::command]
fn generate_text_edit(
    project_path: String,
    drawing: String,
    expected_revision: String,
    request: cad_toolkit::text::TextEditRequest,
) -> Result<serde_json::Value, String> {
    generate_checked_edit(
        project_path,
        drawing,
        expected_revision,
        |source, drawing| cad_toolkit::text::generate(source, drawing, &request),
    )
}

fn generate_checked_edit(
    project_path: String,
    drawing: String,
    expected_revision: String,
    generate: impl FnOnce(
        &cad_model::ProjectSource,
        &str,
    ) -> cad_toolkit::Result<cad_toolkit::drafting::GeneratedEdit>,
) -> Result<serde_json::Value, String> {
    let root = Path::new(&project_path);
    ensure_jww_source_editable(root)?;
    let files = cad_model::source_manifest(root).map_err(|e| e.to_string())?;
    let source = cad_model::load_project(root).map_err(|e| e.to_string())?;
    if cad_edit::editor_state(&source, &drawing)
        .map_err(|e| e.to_string())?
        .revision
        != expected_revision
    {
        return Err("revision_conflict: drawing changed before generation".into());
    }
    let generated = generate(&source, &drawing).map_err(|e| e.to_string())?;
    let edit = cad_edit::DrawingEditRequest {
        drawing,
        expected_revision,
        operation: generated.operation,
    };
    let preview = cad_edit::preview_edit(root, &edit).map_err(|e| e.to_string())?;
    if preview.source_files != files {
        return Err("revision_conflict: sources changed during generation".into());
    }
    #[cfg(not(feature = "massing"))]
    let analysis_report = serde_json::Value::Null;
    #[cfg(feature = "massing")]
    let analysis_report=generated.analysis_report.map(|analysis|serde_json::json!({"schema_version":"cad-massing-review/1","project_path":project_path,"drawing":edit.drawing,"drawing_revision":edit.expected_revision,"source_files":files,"analysis":analysis}));
    Ok(
        serde_json::json!({"operation":cad_edit::EditOperation::SourceChecked {operation:Box::new(edit.operation),expected_files:files},"warnings":generated.warnings,"analysis_report":analysis_report}),
    )
}

#[tauri::command]
fn measure_drawing(
    project_path: String,
    drawing: String,
    entity_ids: Vec<String>,
    area_mode: Option<cad_toolkit::measure::AreaMode>,
    curve_tolerance_mm: Option<f64>,
) -> Result<cad_toolkit::measure::MeasurementReport, String> {
    let snapshot = cad_git::snapshot(Path::new(&project_path), &cad_git::Revision::Worktree)
        .map_err(|e| e.to_string())?;
    let check = cad_check::check_loaded_project(&snapshot.source);
    if !check.is_ok() {
        return Err(format!("measurement source failed validation: {check:?}"));
    }
    cad_toolkit::measure::measure_project_with_options(
        &snapshot.source,
        Some(&drawing),
        &entity_ids,
        cad_toolkit::measure::MeasurementOptions {
            area_mode: area_mode.unwrap_or_default(),
            curve_tolerance_mm: curve_tolerance_mm.unwrap_or(0.1),
        },
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn find_hatch_region(
    project_path: String,
    drawing: String,
    point: [f64; 2],
) -> Result<Vec<Vec<[f64; 2]>>, String> {
    let project = cad_model::load_project(&project_path).map_err(|error| error.to_string())?;
    cad_edit::region_hatch::hatch_region(&project, &drawing, point)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn load_block_contents(
    project_path: String,
    drawing: String,
    block: String,
    entities: Option<Vec<cad_model::Entity>>,
    remove_entity_id: Option<String>,
    dimension_resolutions: Option<std::collections::BTreeMap<String, String>>,
) -> Result<serde_json::Value, String> {
    let revision = cad_edit::block_edit::block_content_revision(Path::new(&project_path), &block)
        .map_err(|error| error.to_string())?;
    let mut project = cad_model::load_project(&project_path).map_err(|error| error.to_string())?;
    let definition = project
        .blocks
        .remove(&block)
        .ok_or_else(|| "block not found".to_owned())?;
    let source_entities: Vec<cad_model::Entity> = definition
        .entities
        .iter()
        .map(|record| record.entity.clone())
        .collect();
    let mut content = entities.unwrap_or(source_entities);
    let target = project
        .drawings
        .iter_mut()
        .find(|candidate| candidate.name == drawing)
        .ok_or_else(|| "drawing not found".to_owned())?;
    target.entities = content
        .clone()
        .into_iter()
        .enumerate()
        .map(|(index, entity)| cad_model::EntityRecord {
            line: index + 1,
            entity,
        })
        .collect();
    if let Some(resolutions) = dimension_resolutions {
        for entity in &mut content {
            if let Some(action) = resolutions.get(entity.id().as_str()) {
                match action.as_str() {
                    "detach" => cad_model::detach_dimension(&project, entity)?,
                    "delete" => (),
                    _ => return Err("unknown dimension resolution".to_owned()),
                }
            }
        }
        content.retain(|entity| {
            resolutions
                .get(entity.id().as_str())
                .is_none_or(|action| action != "delete")
        });
    }
    if let Some(id) = remove_entity_id {
        content.retain(|entity| entity.id().as_str() != id);
    }
    let target = project
        .drawings
        .iter_mut()
        .find(|candidate| candidate.name == drawing)
        .expect("drawing resolved above");
    if let Some(active_layout) = target
        .layouts
        .layouts
        .get_mut(&target.layouts.active_layout)
    {
        active_layout.viewports.clear();
        active_layout.plot_area = None;
    }
    target.entities = content
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, entity)| cad_model::EntityRecord {
            line: index + 1,
            entity,
        })
        .collect();
    let svg = cad_render_svg::render_drawing_svg(&project, &drawing)
        .map_err(|error| error.to_string())?;
    if cad_edit::block_edit::block_content_revision(Path::new(&project_path), &block)
        .map_err(|error| error.to_string())?
        != revision
    {
        return Err("revision_conflict: block changed while loading".to_owned());
    }
    Ok(
        serde_json::json!({ "block": block, "name": definition.config.name, "revision": revision, "entities": content, "svg": svg }),
    )
}

fn run_locked_drawing_mutation(
    edit_manager: &DrawingEditManager,
    snap_manager: &SnapCacheManager,
    project_path: &Path,
    precheck: impl FnOnce(&Path) -> Result<(), String>,
    mutate: impl FnOnce(&Path) -> cad_edit::EditResult<cad_edit::DrawingEditResult>,
) -> Result<cad_edit::DrawingEditResult, String> {
    recover_project_sources(project_path)?;
    ensure_jww_source_editable(project_path)?;
    precheck(project_path)?;
    let _guard = edit_manager
        .update
        .lock()
        .map_err(|_| "drawing edit lock is poisoned".to_owned())?;
    let result = mutate(project_path).map_err(|error| error.to_string())?;
    *snap_manager
        .cache
        .lock()
        .map_err(|_| "snap cache lock is poisoned".to_owned())? = None;
    Ok(result)
}

#[tauri::command]
fn apply_block_contents(
    edit_manager: State<'_, DrawingEditManager>,
    snap_manager: State<'_, SnapCacheManager>,
    project_path: String,
    request: cad_edit::block_edit::BlockEditRequest,
) -> Result<cad_edit::DrawingEditResult, String> {
    run_locked_drawing_mutation(
        &edit_manager,
        &snap_manager,
        Path::new(&project_path),
        |_| Ok(()),
        |root| cad_edit::block_edit::apply_block_edit(root, &request),
    )
}

#[tauri::command]
fn apply_drawing_edit(
    edit_manager: State<'_, DrawingEditManager>,
    snap_manager: State<'_, SnapCacheManager>,
    project_path: String,
    request: cad_edit::DrawingEditRequest,
) -> Result<cad_edit::DrawingEditResult, String> {
    run_locked_drawing_mutation(
        &edit_manager,
        &snap_manager,
        Path::new(&project_path),
        |root| ensure_jww_drawing_edit_compatible(root, &request),
        |root| cad_edit::apply_edit(root, &request),
    )
}

#[tauri::command]
fn undo_drawing_edit(
    edit_manager: State<'_, DrawingEditManager>,
    snap_manager: State<'_, SnapCacheManager>,
    project_path: String,
    request: cad_edit::DrawingHistoryRequest,
) -> Result<cad_edit::DrawingEditResult, String> {
    run_locked_drawing_mutation(
        &edit_manager,
        &snap_manager,
        Path::new(&project_path),
        |_| Ok(()),
        |root| cad_edit::undo_drawing_edit(root, &request),
    )
}

#[tauri::command]
fn redo_drawing_edit(
    edit_manager: State<'_, DrawingEditManager>,
    snap_manager: State<'_, SnapCacheManager>,
    project_path: String,
    request: cad_edit::DrawingHistoryRequest,
) -> Result<cad_edit::DrawingEditResult, String> {
    run_locked_drawing_mutation(
        &edit_manager,
        &snap_manager,
        Path::new(&project_path),
        |_| Ok(()),
        |root| cad_edit::redo_drawing_edit(root, &request),
    )
}

#[tauri::command]
fn list_drawing_history(
    project_path: String,
    drawing: String,
) -> Result<cad_edit::DrawingHistoryState, String> {
    recover_project_sources(Path::new(&project_path))?;
    cad_edit::list_drawing_history(Path::new(&project_path), &drawing)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn clear_drawing_history(
    edit_manager: State<'_, DrawingEditManager>,
    project_path: String,
    drawing: String,
) -> Result<(), String> {
    recover_project_sources(Path::new(&project_path))?;
    let _guard = edit_manager
        .update
        .lock()
        .map_err(|_| "drawing edit lock is poisoned".to_owned())?;
    cad_edit::clear_drawing_history(Path::new(&project_path), &drawing)
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn query_snap(
    manager: State<'_, SnapCacheManager>,
    project_path: String,
    drawing: String,
    revision: String,
    point: [f64; 2],
    tolerance_mm: f64,
    modes: Vec<cad_edit::SnapKind>,
    reference_point: Option<[f64; 2]>,
) -> Result<Option<cad_edit::SnapCandidate>, String> {
    Ok(
        cached_snap_index(&manager, &project_path, &drawing, &revision)?.query_with_reference(
            point,
            tolerance_mm,
            &modes,
            reference_point,
        ),
    )
}

fn cached_snap_index(
    manager: &SnapCacheManager,
    project_path: &str,
    drawing: &str,
    revision: &str,
) -> Result<Arc<cad_edit::SnapIndex>, String> {
    let (actual_revision, layers_revision) =
        validated_snap_revisions(Path::new(project_path), drawing, revision)?;
    let cached = manager
        .cache
        .lock()
        .map_err(|_| "snap cache lock is poisoned".to_owned())?
        .as_ref()
        .filter(|entry| {
            entry.project_path == project_path
                && entry.drawing == drawing
                && entry.revision == actual_revision
                && entry.layers_revision == layers_revision
        })
        .map(|entry| Arc::clone(&entry.index));
    let index = if let Some(index) = cached {
        index
    } else {
        let built =
            build_snap_index_for_revision(Path::new(project_path), drawing, &actual_revision)?;
        if validated_snap_revisions(Path::new(project_path), drawing, &actual_revision)?.1
            != layers_revision
        {
            return Err(
                "revision_conflict: layer rules changed while building snap index".to_owned(),
            );
        }
        let mut cache = manager
            .cache
            .lock()
            .map_err(|_| "snap cache lock is poisoned".to_owned())?;
        if let Some(existing) = cache.as_ref().filter(|entry| {
            entry.project_path == project_path
                && entry.drawing == drawing
                && entry.revision == actual_revision
                && entry.layers_revision == layers_revision
        }) {
            Arc::clone(&existing.index)
        } else {
            *cache = Some(SnapCache {
                project_path: project_path.to_owned(),
                drawing: drawing.to_owned(),
                revision: actual_revision,
                layers_revision,
                index: Arc::clone(&built),
            });
            built
        }
    };
    Ok(index)
}

fn build_snap_index_for_revision(
    project_path: &Path,
    drawing: &str,
    expected_revision: &str,
) -> Result<Arc<cad_edit::SnapIndex>, String> {
    build_snap_index_for_revision_with(project_path, drawing, expected_revision, || {})
}

fn build_snap_index_for_revision_with(
    project_path: &Path,
    drawing: &str,
    expected_revision: &str,
    before_load: impl FnOnce(),
) -> Result<Arc<cad_edit::SnapIndex>, String> {
    let before = validated_snap_revisions(project_path, drawing, expected_revision)?;
    before_load();
    let project = cad_model::load_project(project_path)
        .map_err(|error| format!("failed to load project for snapping: {error}"))?;
    let index = Arc::new(
        cad_edit::SnapIndex::build(&project, drawing)
            .map_err(|error| format!("failed to build snap index: {error}"))?,
    );
    if before != validated_snap_revisions(project_path, drawing, expected_revision)? {
        return Err("revision_conflict: layer rules changed while building snap index".to_owned());
    }
    Ok(index)
}

#[cfg(test)]
fn validated_drawing_revision(
    project_path: &Path,
    drawing: &str,
    expected_revision: &str,
) -> Result<String, String> {
    validated_snap_revisions(project_path, drawing, expected_revision).map(|(revision, _)| revision)
}

fn validated_snap_revisions(
    project_path: &Path,
    drawing: &str,
    expected_revision: &str,
) -> Result<(String, String), String> {
    recover_project_sources(project_path)?;
    let mut drawing_components = Path::new(drawing).components();
    if !matches!(
        drawing_components.next(),
        Some(std::path::Component::Normal(_))
    ) || drawing_components.next().is_some()
    {
        return Err(format!("invalid drawing name {drawing:?}"));
    }
    let relative_path = Path::new("drawings").join(drawing).join("entities.ndjson");
    if cad_model::classify_project_source_path(&relative_path)
        != Some(cad_model::ProjectSourceKind::DrawingEntities)
    {
        return Err(format!("invalid drawing name {drawing:?}"));
    }
    let manifest = cad_model::source_manifest_for(project_path, |path| {
        path == relative_path || path == Path::new("rules/layers.toml")
    })
    .map_err(|error| format!("failed to read canonical source manifest: {error}"))?;
    let relative_path = relative_path.to_string_lossy().replace('\\', "/");
    let layers_revision = manifest
        .iter()
        .find(|file| file.relative_path == "rules/layers.toml")
        .map(|file| file.revision.clone())
        .ok_or_else(|| "layer source was not found".to_owned())?;
    let actual_revision = manifest
        .into_iter()
        .find(|file| file.relative_path == relative_path)
        .map(|file| file.revision)
        .ok_or_else(|| format!("drawing source {relative_path:?} was not found"))?;
    if actual_revision != expected_revision {
        return Err(format!(
            "revision_conflict: drawing changed before snap query (expected {expected_revision}, found {actual_revision})"
        ));
    }
    Ok((actual_revision, layers_revision))
}

#[tauri::command]
fn import_jww(jww_path: String, out_dir: String) -> Result<ProjectState, String> {
    let report = cad_import_jww::import_jww_file_with_options(
        &jww_path,
        &out_dir,
        cad_import_jww::ImportOptions::default(),
    )
    .map_err(|error| format!("failed to import JWW: {error}"))?;
    let mut state = open_project_state(Path::new(&out_dir))?;
    state.import_warning_count = Some(report.warnings.len());
    Ok(state)
}

#[tauri::command]
fn import_dxf(
    input_path: String,
    output_path: String,
    report_path: String,
    unit_mm: Option<f64>,
) -> Result<cad_exchange::files::FileExchangeReport, String> {
    if report_path == "-" {
        return Err("Desktop DXF exchange requires a saved report".into());
    }
    cad_exchange::files::import_dxf(
        Path::new(&input_path),
        Path::new(&output_path),
        Path::new(&report_path),
        unit_mm,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn export_dxf(
    project_path: String,
    drawing: String,
    output_path: String,
    report_path: String,
    strict: bool,
) -> Result<cad_exchange::files::FileExchangeReport, String> {
    if report_path == "-" {
        return Err("Desktop DXF exchange requires a saved report".into());
    }
    cad_exchange::files::export_dxf(
        Path::new(&project_path),
        &drawing,
        Path::new(&output_path),
        Path::new(&report_path),
        strict,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn update_layer_rules(
    manager: State<'_, LayerRulesUpdateManager>,
    project_path: String,
    patch: LayerRulesPatch,
) -> Result<LayerMutationResult, String> {
    ensure_jww_source_editable(Path::new(&project_path))?;
    if cad_model::load_jww_preservation_manifest(Path::new(&project_path))
        .map_err(|error| format!("failed to validate JWW compatibility: {error}"))?
        .is_some()
    {
        return Err("jww_incompatible_edit: layer and palette edits cannot yet preserve the original JWW v600 header losslessly".to_owned());
    }
    let _guard = manager
        .update
        .lock()
        .map_err(|_| "layer update lock is poisoned".to_owned())?;
    update_layer_rules_for_path(Path::new(&project_path), &patch)
}

#[tauri::command]
fn export_jww(
    project_path: String,
    drawing: String,
    output_path: String,
    allow_lossy: bool,
    overwrite: bool,
) -> Result<cad_export_jww::ExportReport, String> {
    recover_project_sources(Path::new(&project_path))?;
    let report_path = PathBuf::from(format!("{output_path}.report.json"));
    cad_export_jww::export_jww_file_with_report(
        project_path,
        &drawing,
        &output_path,
        report_path,
        cad_export_jww::ExportOptions {
            allow_lossy,
            overwrite,
            strict_approximations: !allow_lossy,
        },
    )
    .map_err(|error| format!("failed to export JWW: {error}"))
}

#[tauri::command]
fn export_jww_preserving(
    project_path: String,
    drawing: String,
    output_path: String,
    overwrite: bool,
) -> Result<cad_export_jww::ExportReport, String> {
    recover_project_sources(Path::new(&project_path))?;
    let report_path = PathBuf::from(format!("{output_path}.report.json"));
    cad_export_jww::export_jww_file_preserving_with_report(
        project_path,
        &drawing,
        &output_path,
        report_path,
        overwrite,
    )
    .map_err(|error| format!("failed to preserve JWW: {error}"))
}

#[tauri::command]
fn extract_original_jww(
    project_path: String,
    output_path: String,
    overwrite: bool,
) -> Result<(), String> {
    recover_project_sources(Path::new(&project_path))?;
    cad_export_jww::extract_original_jww(project_path, output_path, overwrite)
        .map_err(|error| format!("failed to extract original JWW: {error}"))
}

#[tauri::command]
fn preview_drawing_pdf(project_path: String, drawing: String) -> Result<Vec<u8>, String> {
    recover_project_sources(Path::new(&project_path))?;
    cad_render_pdf::preview_drawing_pdf(&project_path, &drawing, None, &[])
        .map_err(|error| format!("failed to preview PDF: {error}"))
}

#[tauri::command]
fn export_drawing_pdf(
    project_path: String,
    drawing: String,
    layout: Option<String>,
    output_path: String,
    overwrite: bool,
    expected_files: Vec<cad_edit::HistoryFileRevision>,
) -> Result<(), String> {
    recover_project_sources(Path::new(&project_path))?;
    cad_render_pdf::export_drawing_pdf(
        &project_path,
        &drawing,
        layout.as_deref(),
        &output_path,
        cad_render_pdf::PdfExportOptions {
            overwrite,
            expected_files: expected_files
                .into_iter()
                .map(|file| cad_render_pdf::PdfFileRevision {
                    relative_path: file.relative_path,
                    revision: file.revision,
                    exists: file.exists,
                })
                .collect(),
        },
    )
    .map_err(|error| format!("failed to export PDF: {error}"))
}

#[tauri::command]
fn write_ai_context(
    head_cache: State<'_, HeadSnapshotCache>,
    project_path: String,
    view_mode: String,
    selected_entity_id: String,
) -> Result<AiContextState, String> {
    Ok(write_ai_context_for_path_with_cache(
        Path::new(&project_path),
        &view_mode,
        &selected_entity_id,
        &head_cache,
    ))
}

#[tauri::command]
fn create_comment(
    project_path: String,
    request: CommentCreateRequest,
) -> Result<CommentMutationResult, String> {
    mutate_comments(
        Path::new(&project_path),
        &request.drawing,
        &request.expected_revision,
        "comment.create",
        |comments, project| {
            if request.text.trim().is_empty() {
                return Err("comment text must not be empty".to_owned());
            }
            if !request.anchor.x.is_finite() || !request.anchor.y.is_finite() {
                return Err("comment anchor must be finite".into());
            }
            if let Some(expected) = &request.expected_drawing_revision {
                let actual = cad_edit::editor_state(project, &request.drawing)
                    .map_err(|e| e.to_string())?
                    .revision;
                if expected != &actual {
                    return Err("revision_conflict: drawing changed before comment creation".into());
                }
            }
            let drawing = project
                .drawings
                .iter()
                .find(|drawing| drawing.name == request.drawing)
                .ok_or_else(|| format!("drawing {:?} was not found", request.drawing))?;
            if !drawing
                .entities
                .iter()
                .any(|entity| entity.entity.id().as_str() == request.entity_id)
            {
                return Err(format!("entity {:?} was not found", request.entity_id));
            }
            comments.push(CommentRecord {
                schema_version: default_schema_version(),
                id: format!("cmt_{}", Ulid::new()),
                drawing: request.drawing.clone(),
                anchor: Some(request.anchor.clone()),
                entity_ids: vec![request.entity_id.clone()],
                text: request.text.clone(),
                status: "open".to_owned(),
                binding: Some(
                    cad_model::bind_comment_entity(
                        project,
                        &request.drawing,
                        &request.entity_id,
                        cad_git::head_oid(Path::new(&project_path)),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                binding_state: None,
                extra: Default::default(),
            });
            Ok(())
        },
    )
}

#[tauri::command]
fn update_comment_status(
    project_path: String,
    request: CommentStatusRequest,
) -> Result<CommentMutationResult, String> {
    mutate_comments(
        Path::new(&project_path),
        &request.drawing,
        &request.expected_revision,
        "comment.status",
        |comments, _| {
            if !matches!(request.status.as_str(), "open" | "resolved") {
                return Err("comment status must be open or resolved".to_owned());
            }
            let comment = comments
                .iter_mut()
                .find(|comment| comment.id == request.comment_id)
                .ok_or_else(|| format!("comment {:?} was not found", request.comment_id))?;
            comment.status = request.status.clone();
            Ok(())
        },
    )
}

fn mutate_comments<F>(
    project_path: &Path,
    drawing: &str,
    expected_revision: &str,
    operation: &str,
    mutation: F,
) -> Result<CommentMutationResult, String>
where
    F: FnOnce(&mut Vec<CommentRecord>, &cad_model::ProjectSource) -> Result<(), String>,
{
    recover_project_sources(project_path)?;
    cad_edit::with_history_lock(|| {
        mutate_comments_locked(
            project_path,
            drawing,
            expected_revision,
            operation,
            mutation,
        )
        .map_err(cad_edit::EditError::HistoryUnavailable)
    })
    .map_err(|error| error.to_string())
}

fn mutate_comments_locked<F>(
    project_path: &Path,
    drawing: &str,
    expected_revision: &str,
    operation: &str,
    mutation: F,
) -> Result<CommentMutationResult, String>
where
    F: FnOnce(&mut Vec<CommentRecord>, &cad_model::ProjectSource) -> Result<(), String>,
{
    static COMMENT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = COMMENT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "comment update lock is poisoned".to_owned())?;
    let relative_path = format!("comments/{drawing}.ndjson");
    let path = project_path.join(&relative_path);
    let original_input = cad_edit::read_history_file(project_path, &relative_path)
        .map_err(|error| format!("failed to read comments: {error}"))?;
    let source_files = comment_geometry_manifest(project_path)?;
    let project = cad_model::load_project(project_path).map_err(|error| error.to_string())?;
    if !project
        .drawings
        .iter()
        .any(|candidate| candidate.name == drawing)
    {
        return Err(format!("drawing {drawing:?} was not found"));
    }
    let original_exists = original_input.exists;
    let original_permissions = original_input.permissions;
    let original = original_input.bytes;
    let actual_revision = blake3::hash(&original).to_hex().to_string();
    if actual_revision != expected_revision {
        return Err(format!(
            "revision_conflict: comments changed (expected {expected_revision}, found {actual_revision})"
        ));
    }
    let newline = if original.windows(2).any(|pair| pair == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let trailing_newline = original.ends_with(b"\n");
    let mut comments = parse_comment_records(&original)?;
    mutation(&mut comments, &project)?;
    for comment in &mut comments {
        comment.binding_state = None;
    }
    let mut text = comments
        .iter()
        .map(|comment| serde_json::to_string(comment).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?
        .join(newline);
    if trailing_newline {
        text.push_str(newline);
    }
    let current = cad_edit::read_history_file(project_path, &relative_path)
        .map_err(|error| format!("failed to reread comments: {error}"))?
        .bytes;
    if blake3::hash(&current).to_hex().to_string() != expected_revision {
        return Err("revision_conflict: comments changed before publish".to_owned());
    }
    if comment_geometry_manifest(project_path)? != source_files {
        return Err("revision_conflict: canonical source changed during comment mutation".into());
    }
    let before_input = cad_edit::HistoryFileInput {
        relative_path: relative_path.clone(),
        exists: original_exists,
        bytes: original.clone(),
        permissions: original_permissions.clone(),
    };
    let mut history_stage = cad_edit::stage_history_transaction(
        project_path,
        drawing,
        "drawing",
        operation,
        &[],
        &[before_input],
    )
    .map_err(|error| error.to_string())?;
    let updated_bytes = text.as_bytes().to_vec();
    let after_permissions_snapshot = original_permissions.clone();
    history_stage
        .prepare_after(&[cad_edit::HistoryFileInput {
            relative_path: relative_path.clone(),
            exists: true,
            bytes: updated_bytes.clone(),
            permissions: after_permissions_snapshot.clone(),
        }])
        .map_err(|error| error.to_string())?;
    history_stage
        .prepare_commit_journal()
        .map_err(|error| error.to_string())?;
    let parent = path.parent().ok_or("comments path has no parent")?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("failed to create comments directory: {error}"))?;
    if comment_geometry_manifest(project_path)? != source_files {
        history_stage.abort();
        return Err("revision_conflict: canonical source changed before comment publish".into());
    }
    let publish_result = if original_exists {
        let permissions = original_permissions
            .as_ref()
            .ok_or("comments permissions are unavailable")?;
        cad_edit::atomic_replace_with_permissions(
            &path,
            &updated_bytes,
            expected_revision,
            permissions,
        )
    } else {
        cad_edit::atomic_create(&path, &updated_bytes, after_permissions_snapshot.as_ref())
    };
    if let Err(error) = publish_result {
        history_stage.abort();
        return Err(error.to_string());
    }
    let bytes =
        fs::read(&path).map_err(|error| format!("failed to read updated comments: {error}"))?;
    let history_id = history_stage.history_id().to_owned();
    if let Err(error) = cad_edit::commit_history_stage(&mut history_stage) {
        let rollback = if original_exists {
            if let Some(permissions) = original_permissions.as_ref() {
                let expected = blake3::hash(&updated_bytes).to_hex().to_string();
                cad_edit::atomic_replace_with_permissions(&path, &original, &expected, permissions)
            } else {
                Err(cad_edit::EditError::HistoryUnavailable(
                    "comments permissions are unavailable".to_owned(),
                ))
            }
        } else {
            cad_edit::atomic_delete(
                project_path,
                &relative_path,
                blake3::hash(&updated_bytes).to_hex().as_ref(),
            )
        };
        match rollback {
            Ok(()) => {
                history_stage.abort();
                return Err(error.to_string());
            }
            Err(rollback_error) => {
                history_stage.preserve_for_recovery();
                return Err(rollback_error.to_string());
            }
        }
    }
    evaluate_comment_versions(&project, &mut comments)?;
    Ok(CommentMutationResult {
        drawing: drawing.to_owned(),
        revision: blake3::hash(&bytes).to_hex().to_string(),
        comments,
        history_id: Some(history_id),
        changed_files: vec![relative_path],
    })
}

fn comment_geometry_manifest(project: &Path) -> Result<Vec<cad_model::SourceFileRevision>, String> {
    cad_model::source_manifest_for(project, |path| {
        cad_model::classify_project_source_path(path) != Some(cad_model::ProjectSourceKind::Comment)
    })
    .map_err(|e| e.to_string())
}

fn evaluate_comment_versions(
    project: &cad_model::ProjectSource,
    comments: &mut [CommentRecord],
) -> Result<(), String> {
    let revision = cad_model::comment_source_revision(project).map_err(|e| e.to_string())?;
    for comment in comments {
        comment.binding_state = Some(cad_model::evaluate_comment_binding(
            project,
            &comment.drawing,
            &comment.entity_ids,
            comment.binding.as_ref(),
            &revision,
        ));
    }
    Ok(())
}

fn parse_comment_records(bytes: &[u8]) -> Result<Vec<CommentRecord>, String> {
    String::from_utf8(bytes.to_vec())
        .map_err(|error| format!("comments are not UTF-8: {error}"))?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).map_err(|error| format!("invalid comment: {error}")))
        .collect()
}

fn comment_revision(project_path: &Path, drawing: &str) -> Result<String, String> {
    let relative_path = format!("comments/{drawing}.ndjson");
    let bytes = cad_edit::read_history_file(project_path, &relative_path)
        .map_err(|error| format!("failed to read comments: {error}"))?
        .bytes;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

#[tauri::command]
fn start_project_watch<R: Runtime>(
    app: tauri::AppHandle<R>,
    manager: State<'_, ProjectWatchManager>,
    project_path: String,
) -> Result<ProjectWatchState, String> {
    let root = fs::canonicalize(&project_path)
        .map_err(|error| format!("failed to canonicalize project for watching: {error}"))?;
    let event_project_path = project_path.clone();
    let event_app = app.clone();
    let watcher = create_project_watcher(&root, project_path.clone(), move |event| {
        let _ = event_app.emit(PROJECT_WATCH_EVENT, event);
    })?;
    let mut current = manager
        .current
        .lock()
        .map_err(|_| "project watcher state is poisoned".to_owned())?;
    *current = Some(watcher);
    Ok(ProjectWatchState {
        project_path: event_project_path,
        status: "watching".to_owned(),
        debounce_ms: PROJECT_WATCH_DEBOUNCE_MS,
    })
}

#[tauri::command]
fn stop_project_watch(manager: State<'_, ProjectWatchManager>) -> Result<(), String> {
    let mut current = manager
        .current
        .lock()
        .map_err(|_| "project watcher state is poisoned".to_owned())?;
    *current = None;
    Ok(())
}

#[tauri::command]
fn load_last_project<R: Runtime>(app: tauri::AppHandle<R>) -> Result<Option<String>, String> {
    let path = last_project_path(&app)?;
    if !path.exists() {
        return Ok(None);
    }
    let value = fs::read_to_string(&path)
        .map_err(|error| format!("failed to read last project: {error}"))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_owned()))
    }
}

#[tauri::command]
fn save_last_project<R: Runtime>(
    app: tauri::AppHandle<R>,
    project_path: String,
) -> Result<(), String> {
    let path = last_project_path(&app)?;
    let Some(parent) = path.parent() else {
        return Err("last project path has no parent".to_owned());
    };
    fs::create_dir_all(parent)
        .map_err(|error| format!("failed to create app config dir: {error}"))?;
    cad_edit::atomic_publish(&path, project_path.as_bytes(), true)
        .map_err(|error| format!("failed to save last project: {error}"))
}

pub fn run() {
    let builder = tauri::Builder::default()
        .manage(ProjectWatchManager::default())
        .manage(HeadSnapshotCache::default())
        .manage(LayerRulesUpdateManager::default())
        .manage(DrawingEditManager::default())
        .manage(SnapCacheManager::default());
    #[cfg(feature = "desktop-e2e")]
    let builder = builder
        .plugin(tauri_plugin_wdio_webdriver::init())
        .plugin(tauri_plugin_wdio::init());
    builder
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            open_project,
            create_project,
            add_drawing,
            duplicate_drawing,
            run_review,
            apply_drawing_edit,
            preview_drawing_edit,
            generate_drafting_edit,
            #[cfg(feature = "massing")]
            save_massing_analysis_report,
            preview_sheet_viewports,
            apply_sheet_viewports,
            generate_text_edit,
            preview_git_stage,
            preview_git_merge,
            apply_git_merge,
            load_entity_history,
            load_entity_blame,
            apply_git_stage,
            preview_git_commit,
            copy_cad_entities,
            preview_cad_paste,
            apply_cad_paste,
            save_cad_part,
            load_cad_part,
            load_jws_part,
            list_cad_part_library,
            load_cad_library_part,
            apply_git_commit,
            measure_drawing,
            find_hatch_region,
            load_block_contents,
            apply_block_contents,
            undo_drawing_edit,
            redo_drawing_edit,
            list_drawing_history,
            clear_drawing_history,
            query_snap,
            import_jww,
            import_dxf,
            export_dxf,
            export_jww,
            export_jww_preserving,
            extract_original_jww,
            export_drawing_pdf,
            preview_drawing_pdf,
            update_layer_rules,
            create_comment,
            update_comment_status,
            write_ai_context,
            start_project_watch,
            stop_project_watch,
            load_last_project,
            save_last_project
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

fn recover_project_sources(project_path: &Path) -> Result<(), String> {
    cad_edit::with_history_lock(|| cad_edit::recover_source_transactions(project_path))
        .map_err(|error| format!("failed to recover source transaction: {error}"))
}

fn ensure_jww_source_editable(project_path: &Path) -> Result<(), String> {
    let Some(compatibility) = cad_model::jww_project_compatibility(project_path)
        .map_err(|error| format!("failed to validate JWW compatibility: {error}"))?
    else {
        return Ok(());
    };
    if compatibility.state == cad_model::JwwCompatibilityState::EditableLossless
        && compatibility.original_verified
        && compatibility.edit_capability == cad_model::JwwEditCapability::MappedV600
    {
        Ok(())
    } else {
        Err(format!(
            "jww_read_only: {}",
            compatibility.reason.unwrap_or_else(|| {
                "the preserved JWW has no verified editable record mapping".to_owned()
            })
        ))
    }
}

fn ensure_jww_drawing_edit_compatible(
    project_path: &Path,
    request: &cad_edit::DrawingEditRequest,
) -> Result<(), String> {
    if cad_model::load_jww_preservation_manifest(project_path)
        .map_err(|error| format!("failed to validate JWW compatibility: {error}"))?
        .is_none()
    {
        return Ok(());
    }
    if jww_operation_changes_unpreserved_fields(&request.operation) {
        return Err(
            "jww_incompatible_edit: layout and hatch records are not yet losslessly editable"
                .to_owned(),
        );
    }
    Ok(())
}

fn jww_operation_changes_unpreserved_fields(operation: &cad_edit::EditOperation) -> bool {
    match operation {
        cad_edit::EditOperation::SourceChecked { operation, .. }
        | cad_edit::EditOperation::ResolveDimensions { operation, .. } => {
            jww_operation_changes_unpreserved_fields(operation)
        }
        cad_edit::EditOperation::Batch { operations } => operations
            .iter()
            .any(jww_operation_changes_unpreserved_fields),
        cad_edit::EditOperation::Create { entity }
        | cad_edit::EditOperation::Replace { entity, .. } => matches!(
            entity.get("type").and_then(serde_json::Value::as_str),
            Some("hatch")
        ),
        cad_edit::EditOperation::UpdateHatch { .. }
        | cad_edit::EditOperation::UpdateLayout { .. } => true,
        _ => false,
    }
}

fn open_project_state(project_path: &Path) -> Result<ProjectState, String> {
    recover_project_sources(project_path)?;
    let source = cad_model::load_project(project_path)
        .map_err(|error| format!("failed to load project: {error}"))?;
    let compatibility = cad_model::jww_project_compatibility(project_path)
        .map_err(|error| format!("failed to validate JWW compatibility: {error}"))?;
    let read_only_reason = compatibility.as_ref().and_then(|state| {
        if state.state == cad_model::JwwCompatibilityState::EditableLossless
            && state.original_verified
            && state.edit_capability == cad_model::JwwEditCapability::MappedV600
        {
            None
        } else {
            Some(state.reason.clone().unwrap_or_else(|| {
                "the preserved JWW has no verified editable record mapping".to_owned()
            }))
        }
    });
    Ok(ProjectState {
        project_path: project_path.to_string_lossy().into_owned(),
        project_name: source.project.name,
        drawings: source
            .drawings
            .iter()
            .map(|drawing| drawing.name.clone())
            .collect(),
        is_git_project: head_snapshot::git_root(project_path).is_ok(),
        editable: read_only_reason.is_none(),
        read_only_reason,
        import_warning_count: None,
        jww_compatibility_state: compatibility.as_ref().map(|state| state.state),
        jww_compatibility_reason: compatibility
            .as_ref()
            .and_then(|state| state.reason.clone()),
        jww_edit_capability: compatibility.map(|state| state.edit_capability),
    })
}

#[cfg(test)]
fn run_review_for_path(project_path: &Path) -> Result<ReviewArtifacts, String> {
    run_review_for_drawing(project_path, None)
}

#[cfg(test)]
fn run_review_for_drawing(
    project_path: &Path,
    requested_drawing: Option<&str>,
) -> Result<ReviewArtifacts, String> {
    run_review_for_drawing_with_cache(
        project_path,
        requested_drawing,
        &HeadSnapshotCache::default(),
    )
}

fn run_review_for_drawing_with_cache(
    project_path: &Path,
    requested_drawing: Option<&str>,
    head_cache: &HeadSnapshotCache,
) -> Result<ReviewArtifacts, String> {
    run_review_for_drawing_with_hook(project_path, requested_drawing, head_cache, || {})
}

fn run_review_for_drawing_with_hook(
    project_path: &Path,
    requested_drawing: Option<&str>,
    head_cache: &HeadSnapshotCache,
    after_load: impl FnOnce(),
) -> Result<ReviewArtifacts, String> {
    recover_project_sources(project_path)?;
    let source_files =
        cad_model::source_manifest(project_path).map_err(|error| error.to_string())?;
    let head = cad_model::load_project(project_path)
        .map_err(|error| format!("failed to load project: {error}"))?;
    after_load();
    let drawing_name = requested_drawing
        .map(str::to_owned)
        .or_else(|| head.drawings.first().map(|drawing| drawing.name.clone()))
        .ok_or_else(|| "project has no drawings".to_owned())?;
    if !head
        .drawings
        .iter()
        .any(|drawing| drawing.name == drawing_name)
    {
        return Err(format!("drawing {drawing_name:?} was not found"));
    }
    let mut check = cad_check::check_loaded_project(&head);
    let drawing_prefix = format!("drawings/{drawing_name}/");
    check.diagnostics.retain(|diagnostic| {
        !diagnostic.file.starts_with("drawings/")
            || diagnostic.file.starts_with(&drawing_prefix)
            || is_project_wide_diagnostic(diagnostic)
    });
    check.status = if check
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == cad_check::Severity::Error)
    {
        cad_check::CheckStatus::Error
    } else {
        cad_check::CheckStatus::Ok
    };
    let sheet_svg = cad_render_svg::render_drawing_svg(&head, &drawing_name)
        .map_err(|error| format!("failed to render SVG: {error}"))?;
    let (mut comments, comment_diagnostics) =
        load_comments_for_drawing(project_path, &drawing_name);
    evaluate_comment_versions(&head, &mut comments)?;
    let comments_revision = comment_revision(project_path, &drawing_name)
        .unwrap_or_else(|_| blake3::hash(&[]).to_hex().to_string());
    check.diagnostics.extend(comment_diagnostics);
    let editor = cad_edit::editor_state(&head, &drawing_name)
        .map_err(|error| format!("failed to load editor state: {error}"))?;
    let diff_result = head_cache.load(project_path).map(|base| {
        let diff = cad_diff::diff_selected_drawing(&base, &head, Some(&drawing_name));
        let diff_svg = cad_diff::render_diff_svg(&base, &head, &diff);
        (diff, diff_svg)
    });

    let (diff, diff_svg, diff_unavailable) = match diff_result {
        Ok((diff, diff_svg)) => (Some(diff), Some(diff_svg), None),
        Err(message) => (None, None, Some(message)),
    };

    let blocks = head
        .blocks
        .values()
        .map(|block| {
            Ok(BlockWorkspaceState {
                id: block.id.clone(),
                name: block.config.name.clone(),
                entity_count: block.entities.len(),
                revision: cad_edit::block_definition_revision(&head.root, &block.id)
                    .map_err(|error| error.to_string())?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let layouts_revision =
        cad_edit::layout_revision(&head.root, &drawing_name).map_err(|error| error.to_string())?;
    let layouts = head
        .drawings
        .iter()
        .find(|drawing| drawing.name == drawing_name)
        .map(|drawing| {
            drawing
                .layouts
                .layouts
                .iter()
                .map(|(id, layout)| LayoutWorkspaceState {
                    id: id.clone(),
                    paper: layout.paper.clone(),
                    orientation: layout.orientation.clone(),
                    scale: layout.scale.clone(),
                    origin: layout.origin,
                    margins: layout.margins,
                    plot_area: layout.plot_area,
                    viewports: layout.viewports.clone(),
                    active: id == &drawing.layouts.active_layout,
                    revision: layouts_revision.clone(),
                })
                .collect()
        })
        .unwrap_or_default();

    let artifacts = ReviewArtifacts {
        project_name: head.project.name.clone(),
        drawing_names: head
            .drawings
            .iter()
            .map(|drawing| drawing.name.clone())
            .collect(),
        current_drawing: drawing_name.clone(),
        sheet_svg,
        diff_svg,
        check,
        diff,
        comments,
        comments_revision,
        diff_unavailable,
        layers: layer_workspace_state_for_drawing(&head, Some(&drawing_name)),
        editor,
        blocks,
        layouts,
        comparison: None,
    };
    if cad_model::source_manifest(project_path).map_err(|error| error.to_string())? != source_files
    {
        return Err("revision_conflict: project source changed during review".to_owned());
    }
    Ok(artifacts)
}

fn is_project_wide_diagnostic(diagnostic: &cad_check::CheckDiagnostic) -> bool {
    diagnostic.code == "reference.duplicate_id" || diagnostic.code.starts_with("project.")
}

fn layer_workspace_state(project: &cad_model::ProjectSource) -> LayerWorkspaceState {
    layer_workspace_state_for_drawing(project, None)
}

fn layer_workspace_state_for_drawing(
    project: &cad_model::ProjectSource,
    drawing_name: Option<&str>,
) -> LayerWorkspaceState {
    let mut usage = std::collections::BTreeMap::<String, usize>::new();
    for drawing in project
        .drawings
        .iter()
        .filter(|drawing| drawing_name.is_none_or(|name| drawing.name == name))
    {
        for record in &drawing.entities {
            *usage.entry(record.entity.layer().to_owned()).or_default() += 1;
        }
    }
    let mut groups = project
        .layers
        .groups
        .iter()
        .map(|(id, group)| LayerWorkspaceGroup {
            id: id.clone(),
            name: group.name.clone(),
            order: group.order,
            scale_denominator: group.scale_denominator,
            visible: group.visible,
            locked: group.locked,
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|group| (group.order, group.id.clone()));
    if groups.is_empty() {
        groups.push(LayerWorkspaceGroup {
            id: "default".to_owned(),
            name: "Default".to_owned(),
            order: 0,
            scale_denominator: 1.0,
            visible: true,
            locked: false,
        });
    }
    let mut layers = project
        .layers
        .layers
        .iter()
        .map(|(id, layer)| LayerWorkspaceLayer {
            id: id.clone(),
            name: layer.name.clone(),
            group: layer.group.clone(),
            order: layer.order,
            visible: layer.visible,
            locked: layer.locked,
            printable: layer.printable,
            used_entity_count: usage.get(id).copied().unwrap_or_default(),
        })
        .collect::<Vec<_>>();
    layers.sort_by_key(|layer| (layer.group.clone(), layer.order, layer.id.clone()));
    LayerWorkspaceState {
        revision: layer_rules_revision(&project.root).unwrap_or_default(),
        active_layer: project.layers.active_layer.clone(),
        groups,
        layers,
    }
}

fn update_layer_rules_for_path(
    project_path: &Path,
    patch: &LayerRulesPatch,
) -> Result<LayerMutationResult, String> {
    recover_project_sources(project_path)?;
    cad_edit::with_history_lock(|| {
        update_layer_rules_for_path_locked(project_path, patch)
            .map_err(cad_edit::EditError::HistoryUnavailable)
    })
    .map_err(|error| error.to_string())
}

fn update_layer_rules_for_path_locked(
    project_path: &Path,
    patch: &LayerRulesPatch,
) -> Result<LayerMutationResult, String> {
    static UPDATE_LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    let _guard = UPDATE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "layer update lock is poisoned".to_owned())?;
    let path = project_path.join("rules/layers.toml");
    let original =
        fs::read(&path).map_err(|error| format!("failed to read layers.toml: {error}"))?;
    let actual_revision = blake3::hash(&original).to_hex().to_string();
    if patch.expected_revision != actual_revision {
        return Err(format!(
            "layers.toml changed outside the editor (expected revision {}, found {}); reload before saving",
            patch.expected_revision, actual_revision
        ));
    }
    let permissions = fs::metadata(&path)
        .map_err(|error| format!("failed to inspect layers.toml: {error}"))?
        .permissions();
    let source = cad_model::load_project(project_path)
        .map_err(|error| format!("failed to load project before layer update: {error}"))?;
    for layer in &patch.layers {
        if !source.layers.layers.contains_key(&layer.id) {
            return Err(format!("layer {:?} does not exist", layer.id));
        }
    }
    for group in &patch.groups {
        if !(source.layers.groups.contains_key(&group.id)
            || group.id == "default" && source.layers.groups.is_empty())
        {
            return Err(format!("layer group {:?} does not exist", group.id));
        }
    }
    if let Some(active_layer) = &patch.active_layer
        && !source.layers.layers.contains_key(active_layer)
    {
        return Err(format!("active layer {active_layer:?} does not exist"));
    }
    let original_bytes = original.clone();
    let text = String::from_utf8(original)
        .map_err(|error| format!("layers.toml is not UTF-8: {error}"))?;
    let mut document = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| format!("failed to parse layers.toml for editing: {error}"))?;
    for layer in &patch.layers {
        if let Some(visible) = layer.visible {
            document["layers"][&layer.id]["visible"] = toml_edit::value(visible);
        }
        if let Some(locked) = layer.locked {
            document["layers"][&layer.id]["locked"] = toml_edit::value(locked);
        }
        if let Some(printable) = layer.printable {
            document["layers"][&layer.id]["printable"] = toml_edit::value(printable);
        }
    }
    for group in &patch.groups {
        if !source.layers.groups.contains_key(&group.id) {
            continue;
        }
        if let Some(visible) = group.visible {
            document["groups"][&group.id]["visible"] = toml_edit::value(visible);
        }
        if let Some(locked) = group.locked {
            document["groups"][&group.id]["locked"] = toml_edit::value(locked);
        }
    }
    if let Some(active_layer) = &patch.active_layer {
        document["active_layer"] = toml_edit::value(active_layer.clone());
    }
    let relative_path = "rules/layers.toml".to_owned();
    let before_permissions = cad_edit::permissions_snapshot(&permissions);
    let mut history_stage = cad_edit::stage_history_transaction(
        project_path,
        patch.drawing.as_deref().unwrap_or("project"),
        "project",
        "layer.update",
        &[],
        &[cad_edit::HistoryFileInput {
            relative_path: relative_path.clone(),
            exists: true,
            bytes: original_bytes.clone(),
            permissions: Some(before_permissions.clone()),
        }],
    )
    .map_err(|error| error.to_string())?;
    let updated_bytes = document.to_string().into_bytes();
    history_stage
        .prepare_after(&[cad_edit::HistoryFileInput {
            relative_path: relative_path.clone(),
            exists: true,
            bytes: updated_bytes.clone(),
            permissions: Some(before_permissions.clone()),
        }])
        .map_err(|error| error.to_string())?;
    history_stage
        .prepare_commit_journal()
        .map_err(|error| error.to_string())?;
    cad_edit::atomic_replace_with_permissions(
        &path,
        &updated_bytes,
        &patch.expected_revision,
        &before_permissions,
    )
    .map_err(|error| error.to_string())?;
    let updated = match cad_model::load_project(project_path) {
        Ok(updated) => updated,
        Err(error) => {
            let expected = blake3::hash(&updated_bytes).to_hex().to_string();
            match cad_edit::atomic_replace_with_permissions(
                &path,
                &original_bytes,
                &expected,
                &before_permissions,
            ) {
                Ok(()) => {
                    history_stage.abort();
                    return Err(format!("failed to reload updated layers: {error}"));
                }
                Err(rollback_error) => {
                    history_stage.preserve_for_recovery();
                    return Err(rollback_error.to_string());
                }
            }
        }
    };
    let history_id = history_stage.history_id().to_owned();
    if let Err(error) = cad_edit::commit_history_stage(&mut history_stage) {
        let expected = blake3::hash(&updated_bytes).to_hex().to_string();
        match cad_edit::atomic_replace_with_permissions(
            &path,
            &original_bytes,
            &expected,
            &before_permissions,
        ) {
            Ok(()) => {
                history_stage.abort();
                return Err(error.to_string());
            }
            Err(rollback_error) => {
                history_stage.preserve_for_recovery();
                return Err(rollback_error.to_string());
            }
        }
    }
    Ok(LayerMutationResult {
        state: layer_workspace_state(&updated),
        history_id: Some(history_id),
        changed_files: vec![relative_path],
    })
}

fn layer_rules_revision(project_path: &Path) -> Result<String, String> {
    cad_edit::read_history_file(project_path, "rules/layers.toml")
        .map(|source| blake3::hash(&source.bytes).to_hex().to_string())
        .map_err(|error| format!("failed to read layers.toml revision: {error}"))
}

fn load_comments_for_drawing(
    project_path: &Path,
    drawing: &str,
) -> (Vec<CommentRecord>, Vec<cad_check::CheckDiagnostic>) {
    let relative_path = format!("comments/{drawing}.ndjson");
    let source = match cad_edit::read_history_file(project_path, &relative_path) {
        Ok(source) => source,
        Err(error) => {
            return (
                Vec::new(),
                vec![comment_diagnostic(
                    &relative_path,
                    None,
                    "comments.read_failed",
                    format!("failed to read comments: {error}"),
                )],
            );
        }
    };
    if !source.exists {
        return (Vec::new(), Vec::new());
    }
    let text = match String::from_utf8(source.bytes) {
        Ok(text) => text,
        Err(error) => {
            return (
                Vec::new(),
                vec![comment_diagnostic(
                    &relative_path,
                    None,
                    "comments.read_failed",
                    format!("comments are not UTF-8: {error}"),
                )],
            );
        }
    };
    let mut comments = Vec::new();
    let mut diagnostics = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<CommentRecord>(line) {
            Ok(comment) => comments.push(comment),
            Err(error) => diagnostics.push(comment_diagnostic(
                &relative_path,
                Some(index + 1),
                "comments.invalid_ndjson",
                format!("failed to parse comment: {error}"),
            )),
        }
    }
    (comments, diagnostics)
}

fn comment_diagnostic(
    file: &str,
    line: Option<usize>,
    code: &str,
    message: String,
) -> cad_check::CheckDiagnostic {
    cad_check::CheckDiagnostic {
        severity: cad_check::Severity::Warning,
        file: file.to_owned(),
        line,
        entity_id: None,
        field: None,
        code: code.to_owned(),
        message,
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn last_project_path<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|path| path.join("last-project.txt"))
        .map_err(|error| format!("failed to resolve app config dir: {error}"))
}

#[cfg(test)]
mod tests;
