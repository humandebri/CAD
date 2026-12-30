//! Core CAD source model crate.
//!
//! This crate owns the typed representation of the NDJSON/TOML source files.
//! Phase 1 reads the local project layout into strict Rust types without
//! checker, renderer, or diff behavior.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;
use ulid::Ulid;

mod dimensions;
pub mod source_schema;
pub use dimensions::*;
mod comment_versions;
pub use comment_versions::*;
mod text_layout;
pub use text_layout::*;
pub const CURRENT_SCHEMA_VERSION: &str = "0.3";

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("failed to read {path}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to list {path}")]
    ListDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML {path}: {source}")]
    Toml {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to parse NDJSON {path}:{line}: {source}")]
    Ndjson {
        path: PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error("empty NDJSON line at {path}:{line}")]
    EmptyNdjsonLine { path: PathBuf, line: usize },
    #[error("unsupported schema_version {found:?} in {path}; expected {expected:?}")]
    UnsupportedSchema {
        path: PathBuf,
        line: Option<usize>,
        found: String,
        expected: &'static str,
    },
    #[error("invalid entity id {value:?}; expected ent_<26-character ULID>")]
    InvalidEntityId { value: String },
    #[error("unsafe canonical source path {path}: {reason}")]
    UnsafeSourcePath { path: PathBuf, reason: String },
    #[error("invalid JWW preservation state at {path}: {reason}")]
    JwwPreservation { path: PathBuf, reason: String },
}

pub type ModelResult<T> = Result<T, ModelError>;
pub type Point = [f64; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSourceKind {
    Project,
    Rule,
    Layout,
    DrawingEntities,
    Comment,
    BlockDefinition,
    BlockEntities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFileRevision {
    pub relative_path: String,
    pub revision: String,
    pub exists: bool,
}

pub const JWW_ORIGINAL_RELATIVE_PATH: &str = "interop/jww/original.jww";
pub const JWW_PRESERVATION_RELATIVE_PATH: &str = "interop/jww/preservation.toml";
pub const JWW_RECORDS_RELATIVE_PATH: &str = "interop/jww/records.ndjson";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JwwEditCapability {
    #[default]
    ExactOnly,
    MappedV600,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JwwCompatibilityState {
    EditableLossless,
    PreservedReadOnly,
    UnsupportedVersion,
    Malformed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JwwPreservationManifest {
    pub schema_version: String,
    pub state: JwwCompatibilityState,
    pub jww_version: Option<u32>,
    pub drawing_name: String,
    pub original_relative_path: String,
    pub original_blake3: String,
    pub original_sha256: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub source_revisions: Vec<SourceFileRevision>,
    #[serde(default)]
    pub edit_capability: JwwEditCapability,
    #[serde(default)]
    pub records_relative_path: Option<String>,
    #[serde(default)]
    pub records_blake3: Option<String>,
    #[serde(default)]
    pub records_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwwProjectCompatibility {
    pub state: JwwCompatibilityState,
    pub reason: Option<String>,
    pub original_verified: bool,
    pub changed_source_paths: Vec<String>,
    pub edit_capability: JwwEditCapability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedJwwPreservationSnapshot {
    pub manifest: JwwPreservationManifest,
    pub original_bytes: Vec<u8>,
    pub record_provenance_bytes: Option<Vec<u8>>,
    pub source_manifest: Vec<SourceFileRevision>,
}

#[must_use]
pub fn classify_project_source_path(relative: &Path) -> Option<ProjectSourceKind> {
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    if relative == Path::new("cad.project.toml") {
        return Some(ProjectSourceKind::Project);
    }
    let components = relative.components().collect::<Vec<_>>();
    let component = |index: usize| components.get(index)?.as_os_str().to_str();
    match (
        component(0),
        components.len(),
        relative.file_name()?.to_str()?,
    ) {
        (Some("rules"), 2, name) if name.ends_with(".toml") => Some(ProjectSourceKind::Rule),
        (Some("drawings"), 3, "layouts.toml") => Some(ProjectSourceKind::Layout),
        (Some("drawings"), 3, "entities.ndjson") => Some(ProjectSourceKind::DrawingEntities),
        (Some("comments"), 2, name) if name.ends_with(".ndjson") => {
            Some(ProjectSourceKind::Comment)
        }
        (Some("blocks"), 3, "definition.toml") => Some(ProjectSourceKind::BlockDefinition),
        (Some("blocks"), 3, "entities.ndjson") => Some(ProjectSourceKind::BlockEntities),
        _ => None,
    }
}

pub fn source_manifest(root: impl AsRef<Path>) -> ModelResult<Vec<SourceFileRevision>> {
    source_manifest_for(root, |_| true)
}

pub fn source_manifest_for(
    root: impl AsRef<Path>,
    include: impl Fn(&Path) -> bool,
) -> ModelResult<Vec<SourceFileRevision>> {
    fn visit(
        root: &Path,
        directory: &Path,
        output: &mut Vec<SourceFileRevision>,
        include: &impl Fn(&Path) -> bool,
    ) -> ModelResult<()> {
        let mut entries = fs::read_dir(directory)
            .map_err(|source| ModelError::ListDir {
                path: directory.to_path_buf(),
                source,
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|source| ModelError::ListDir {
                path: directory.to_path_buf(),
                source,
            })?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let relative = path.strip_prefix(root).expect("visited path is below root");
            if relative
                .components()
                .next()
                .is_some_and(|part| part.as_os_str() == "build")
            {
                continue;
            }
            if relative.components().count() == 1
                && !matches!(
                    relative.file_name().and_then(|name| name.to_str()),
                    Some("rules" | "drawings" | "comments" | "blocks" | "cad.project.toml")
                )
            {
                continue;
            }
            let file_type = entry.file_type().map_err(|source| ModelError::Read {
                path: path.clone(),
                source,
            })?;
            if file_type.is_symlink() {
                let parts = relative.components().collect::<Vec<_>>();
                let may_hide_source_directory = (parts.len() == 1
                    && matches!(
                        parts.first().and_then(|part| part.as_os_str().to_str()),
                        Some("rules" | "drawings" | "comments" | "blocks")
                    ))
                    || (parts.len() == 2
                        && matches!(
                            parts.first().and_then(|part| part.as_os_str().to_str()),
                            Some("drawings" | "blocks")
                        ));
                if classify_project_source_path(relative).is_some() || may_hide_source_directory {
                    return Err(ModelError::UnsafeSourcePath {
                        path,
                        reason: "symlinks are not allowed below canonical source roots".to_owned(),
                    });
                }
                continue;
            }
            if file_type.is_dir() {
                if relative.components().count() == 1
                    && !matches!(
                        relative.file_name().and_then(|name| name.to_str()),
                        Some("rules" | "drawings" | "comments" | "blocks")
                    )
                {
                    continue;
                }
                visit(root, &path, output, include)?;
            } else if file_type.is_file() && classify_project_source_path(relative).is_some() {
                if !include(relative) {
                    continue;
                }
                let bytes = fs::read(&path).map_err(|source| ModelError::Read {
                    path: path.clone(),
                    source,
                })?;
                output.push(SourceFileRevision {
                    relative_path: relative.to_string_lossy().replace('\\', "/"),
                    revision: blake3::hash(&bytes).to_hex().to_string(),
                    exists: true,
                });
            }
        }
        Ok(())
    }

    let root = root.as_ref();
    let mut output = Vec::new();
    visit(root, root, &mut output, &include)?;
    output.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    Ok(output)
}

pub fn jww_relevant_source_manifest(
    root: impl AsRef<Path>,
) -> ModelResult<Vec<SourceFileRevision>> {
    source_manifest(root).map(|files| {
        files
            .into_iter()
            .filter(|file| {
                classify_project_source_path(Path::new(&file.relative_path))
                    != Some(ProjectSourceKind::Comment)
            })
            .collect()
    })
}

pub fn load_jww_preservation_manifest(
    root: impl AsRef<Path>,
) -> ModelResult<Option<JwwPreservationManifest>> {
    let root = root.as_ref();
    let path = root.join(JWW_PRESERVATION_RELATIVE_PATH);
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(ModelError::Read { path, source }),
    }
    let bytes = read_jww_interop_source_bytes(root, Path::new(JWW_PRESERVATION_RELATIVE_PATH))?;
    let text = String::from_utf8(bytes).map_err(|source| ModelError::Read {
        path: path.clone(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, source),
    })?;
    toml::from_str(&text)
        .map(Some)
        .map_err(|source| ModelError::Toml { path, source })
}

fn validate_jww_preservation_manifest(
    root: &Path,
    manifest: &JwwPreservationManifest,
) -> ModelResult<()> {
    let manifest_path = root.join(JWW_PRESERVATION_RELATIVE_PATH);
    if !matches!(manifest.schema_version.as_str(), "0.1" | "0.2" | "0.3") {
        return Err(ModelError::JwwPreservation {
            path: manifest_path,
            reason: format!(
                "unsupported preservation schema {:?}",
                manifest.schema_version
            ),
        });
    }
    if manifest.original_relative_path != JWW_ORIGINAL_RELATIVE_PATH {
        return Err(ModelError::JwwPreservation {
            path: manifest_path,
            reason: "original_relative_path is not canonical".to_owned(),
        });
    }
    Ok(())
}

fn jww_bytes_match(bytes: &[u8], expected_blake3: &str, expected_sha256: &str) -> bool {
    blake3::hash(bytes).to_hex().as_str() == expected_blake3
        && format!("{:x}", Sha256::digest(bytes)) == expected_sha256
}

fn read_jww_record_provenance_bytes(
    root: &Path,
    manifest: &JwwPreservationManifest,
) -> ModelResult<Option<Vec<u8>>> {
    if !jww_record_metadata_is_canonical(manifest) {
        return Err(ModelError::JwwPreservation {
            path: root.join(JWW_PRESERVATION_RELATIVE_PATH),
            reason: "preservation schema and edit capability metadata are inconsistent".to_owned(),
        });
    }
    match manifest.edit_capability {
        JwwEditCapability::ExactOnly => Ok(None),
        JwwEditCapability::MappedV600 => {
            read_jww_interop_source_bytes(root, Path::new(JWW_RECORDS_RELATIVE_PATH)).map(Some)
        }
    }
}

fn jww_record_metadata_is_canonical(manifest: &JwwPreservationManifest) -> bool {
    match manifest.edit_capability {
        JwwEditCapability::ExactOnly => {
            manifest.schema_version == "0.1"
                && manifest.records_relative_path.is_none()
                && manifest.records_blake3.is_none()
                && manifest.records_sha256.is_none()
        }
        JwwEditCapability::MappedV600 => {
            manifest.schema_version == CURRENT_SCHEMA_VERSION
                && manifest.records_relative_path.as_deref() == Some(JWW_RECORDS_RELATIVE_PATH)
                && manifest.records_blake3.is_some()
                && manifest.records_sha256.is_some()
        }
    }
}

pub fn verified_jww_preservation_snapshot(
    root: impl AsRef<Path>,
) -> ModelResult<Option<VerifiedJwwPreservationSnapshot>> {
    verified_jww_preservation_snapshot_with_hook(root.as_ref(), || {})
}

fn verified_jww_preservation_snapshot_with_hook(
    root: &Path,
    after_verified_reads: impl FnOnce(),
) -> ModelResult<Option<VerifiedJwwPreservationSnapshot>> {
    let source_manifest_before = source_manifest(root)?;
    let Some(manifest) = load_jww_preservation_manifest(root)? else {
        return Ok(None);
    };
    validate_jww_preservation_manifest(root, &manifest)?;
    let original_bytes =
        read_jww_interop_source_bytes(root, Path::new(JWW_ORIGINAL_RELATIVE_PATH))?;
    if !jww_bytes_match(
        &original_bytes,
        &manifest.original_blake3,
        &manifest.original_sha256,
    ) {
        return Err(ModelError::JwwPreservation {
            path: root.join(JWW_ORIGINAL_RELATIVE_PATH),
            reason: "preserved JWW original hash does not match the manifest".to_owned(),
        });
    }
    let record_provenance_bytes = read_jww_record_provenance_bytes(root, &manifest)?;
    if let Some(records) = &record_provenance_bytes
        && !jww_bytes_match(
            records,
            manifest.records_blake3.as_deref().expect("validated hash"),
            manifest.records_sha256.as_deref().expect("validated hash"),
        )
    {
        return Err(ModelError::JwwPreservation {
            path: root.join(JWW_RECORDS_RELATIVE_PATH),
            reason: "JWW record provenance hash does not match the manifest".to_owned(),
        });
    }
    after_verified_reads();
    let source_manifest_after = source_manifest(root)?;
    if source_manifest_before != source_manifest_after {
        return Err(ModelError::JwwPreservation {
            path: root.to_path_buf(),
            reason: "revision_conflict: canonical project sources changed while the JWW preservation snapshot was read".to_owned(),
        });
    }
    Ok(Some(VerifiedJwwPreservationSnapshot {
        manifest,
        original_bytes,
        record_provenance_bytes,
        source_manifest: source_manifest_after,
    }))
}

pub fn jww_project_compatibility(
    root: impl AsRef<Path>,
) -> ModelResult<Option<JwwProjectCompatibility>> {
    let root = root.as_ref();
    let Some(manifest) = load_jww_preservation_manifest(root)? else {
        return Ok(None);
    };
    validate_jww_preservation_manifest(root, &manifest)?;
    let original = read_jww_interop_source_bytes(root, Path::new(JWW_ORIGINAL_RELATIVE_PATH))?;
    let original_verified = jww_bytes_match(
        &original,
        &manifest.original_blake3,
        &manifest.original_sha256,
    );
    let records_verified = match manifest.edit_capability {
        JwwEditCapability::ExactOnly => jww_record_metadata_is_canonical(&manifest),
        JwwEditCapability::MappedV600 => {
            let canonical_path = jww_record_metadata_is_canonical(&manifest);
            let expected_blake3 = manifest.records_blake3.as_deref();
            let expected_sha256 = manifest.records_sha256.as_deref();
            if !canonical_path || expected_blake3.is_none() || expected_sha256.is_none() {
                false
            } else {
                read_jww_interop_source_bytes(root, Path::new(JWW_RECORDS_RELATIVE_PATH))
                    .map(|records| {
                        jww_bytes_match(
                            &records,
                            expected_blake3.unwrap(),
                            expected_sha256.unwrap(),
                        )
                    })
                    .unwrap_or(false)
            }
        }
    };
    let current = jww_relevant_source_manifest(root)?;
    let expected = manifest
        .source_revisions
        .iter()
        .map(|file| (file.relative_path.as_str(), (&file.revision, file.exists)))
        .collect::<BTreeMap<_, _>>();
    let actual = current
        .iter()
        .map(|file| (file.relative_path.as_str(), (&file.revision, file.exists)))
        .collect::<BTreeMap<_, _>>();
    let changed_source_paths = expected
        .keys()
        .chain(actual.keys())
        .filter(|path| expected.get(**path) != actual.get(**path))
        .map(|path| (*path).to_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let reason = if !original_verified {
        Some("preserved JWW original hash does not match the manifest".to_owned())
    } else if !records_verified {
        Some("JWW record provenance is missing or failed hash verification".to_owned())
    } else {
        manifest.reason
    };
    Ok(Some(JwwProjectCompatibility {
        state: if original_verified && records_verified {
            manifest.state
        } else {
            JwwCompatibilityState::Malformed
        },
        reason,
        original_verified,
        changed_source_paths,
        edit_capability: if original_verified && records_verified {
            manifest.edit_capability
        } else {
            JwwEditCapability::ExactOnly
        },
    }))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId {
    raw: String,
}

impl EntityId {
    pub fn parse(value: &str) -> ModelResult<Self> {
        let Some(encoded) = value.strip_prefix("ent_") else {
            return Err(ModelError::InvalidEntityId {
                value: value.to_owned(),
            });
        };
        let Ok(_) = Ulid::from_string(encoded) else {
            return Err(ModelError::InvalidEntityId {
                value: value.to_owned(),
            });
        };
        Ok(Self {
            raw: value.to_owned(),
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

impl<'de> Deserialize<'de> for EntityId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        let valid = value
            .strip_prefix("ent_")
            .is_some_and(|encoded| Ulid::from_string(encoded).is_ok());
        if !valid {
            return Err(serde::de::Error::custom(ModelError::InvalidEntityId {
                value,
            }));
        }
        Ok(Self { raw: value })
    }
}

impl Serialize for EntityId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.raw)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    pub schema_version: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerRules {
    #[serde(default)]
    pub groups: BTreeMap<String, LayerGroupDef>,
    #[serde(default)]
    pub active_layer: Option<String>,
    pub layers: BTreeMap<String, LayerDef>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerGroupDef {
    pub name: String,
    pub order: u16,
    pub scale_denominator: f64,
    pub visible: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerDef {
    pub name: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub order: u16,
    #[serde(default)]
    pub locked: bool,
    pub visible: bool,
    pub printable: bool,
    pub color: String,
    pub line_type: String,
    pub line_width: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StyleRules {
    pub colors: BTreeMap<String, ColorDef>,
    pub line_types: BTreeMap<String, LineTypeDef>,
    #[serde(default)]
    pub pens: BTreeMap<String, PenStyleDef>,
    pub text_styles: BTreeMap<String, TextStyleDef>,
    pub dimension_styles: BTreeMap<String, DimensionStyleDef>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColorDef {
    pub rgb: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_rgb: Option<String>,
    pub print_width: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineTypeDef {
    pub dash: Vec<f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PenStyleDef {
    pub color: String,
    pub line_type: String,
    pub line_width: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextStyleDef {
    pub font_family: String,
    pub height: f64,
    pub width: f64,
    pub spacing: f64,
    pub align: TextAlign,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionStyleDef {
    pub text_style: String,
    pub arrow_size: f64,
    pub extension_gap: f64,
    pub precision: u8,
    pub unit: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutConfig {
    pub name: String,
    pub paper: String,
    pub orientation: SheetOrientation,
    pub scale: String,
    pub origin: Point,
    #[serde(default = "default_layout_margins")]
    pub margins: [f64; 4],
    #[serde(default)]
    pub plot_area: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub viewports: Vec<LayoutViewport>,
}

/// A clipped view of model geometry, placed in millimetres from the sheet's lower left.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutViewport {
    pub name: String,
    pub drawing: String,
    pub origin: Point,
    pub at_mm: Point,
    pub size_mm: Point,
    pub scale: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<String>,
}

#[must_use]
pub fn paper_dimensions_mm(paper: &str) -> Option<(f64, f64)> {
    match paper {
        "A0" => Some((841.0, 1189.0)),
        "A1" => Some((594.0, 841.0)),
        "A2" => Some((420.0, 594.0)),
        "A3" => Some((297.0, 420.0)),
        "A4" => Some((210.0, 297.0)),
        _ => None,
    }
}

#[must_use]
pub fn layout_paper_size_mm(layout: &LayoutConfig) -> Option<(f64, f64)> {
    let (short, long) = paper_dimensions_mm(&layout.paper)?;
    Some(match layout.orientation {
        SheetOrientation::Portrait => (short, long),
        SheetOrientation::Landscape => (long, short),
    })
}

pub fn validate_layout_viewports(
    project: &ProjectSource,
    layout: &LayoutConfig,
) -> Result<(), String> {
    let (width, height) = layout_paper_size_mm(layout)
        .ok_or_else(|| "Unsupported viewport sheet paper".to_owned())?;
    if layout.viewports.len() > 32 {
        return Err("A sheet supports at most 32 viewports".into());
    }
    let mut names = std::collections::BTreeSet::new();
    let sheet_scale = parse_layout_scale(&layout.scale).ok_or("Invalid viewport sheet scale")?;
    if !(width * sheet_scale).is_finite() || !(height * sheet_scale).is_finite() {
        return Err("Viewport sheet extent overflows".into());
    }
    for view in &layout.viewports {
        if view.name.trim().is_empty() || view.name.len() > 256 || !names.insert(&view.name) {
            return Err("Viewport names must be nonempty, unique and at most 256 bytes".into());
        }
        if !project
            .drawings
            .iter()
            .any(|drawing| drawing.name == view.drawing)
        {
            return Err(format!(
                "Viewport {:?} references missing drawing {:?}",
                view.name, view.drawing
            ));
        }
        if parse_layout_scale(&view.scale).is_none() {
            return Err(format!("Viewport {:?} has invalid scale", view.name));
        }
        if view.origin.iter().any(|v| !v.is_finite() || v.abs() > 1e9)
            || view.at_mm.iter().any(|v| !v.is_finite() || *v < 0.)
            || view.size_mm.iter().any(|v| !v.is_finite() || *v <= 0.)
            || view.at_mm[0] + view.size_mm[0] > width
            || view.at_mm[1] + view.size_mm[1] > height
        {
            return Err(format!(
                "Viewport {:?} needs a finite origin and a positive rectangle within the paper",
                view.name
            ));
        }
        let scale = parse_layout_scale(&view.scale).unwrap();
        let factor = sheet_scale / scale;
        let at = [
            layout.origin[0] + view.at_mm[0] * sheet_scale,
            layout.origin[1] + view.at_mm[1] * sheet_scale,
        ];
        if !factor.is_finite()
            || factor <= 0.
            || (0..2).any(|i| !(at[i] - view.origin[i] * factor).is_finite())
        {
            return Err("Viewport display transform overflows".into());
        }
        if view.size_mm.iter().any(|size| !(*size * scale).is_finite()) {
            return Err("Viewport model extent overflows".into());
        }
        if view
            .layers
            .iter()
            .any(|layer| !project.layers.layers.contains_key(layer))
            || view
                .layers
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != view.layers.len()
        {
            return Err(format!(
                "Viewport {:?} has missing or repeated layers",
                view.name
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutsConfig {
    pub schema_version: String,
    pub active_layout: String,
    pub layouts: BTreeMap<String, LayoutConfig>,
}

fn default_layout_margins() -> [f64; 4] {
    [0.0; 4]
}

impl LayoutsConfig {
    #[must_use]
    pub fn active(&self) -> Option<&LayoutConfig> {
        self.layouts.get(&self.active_layout)
    }
}

/// Parses a drawing scale and returns model-space millimetres per paper
/// millimetre. Both `1/100` and `1:100` are canonical input forms.
#[must_use]
pub fn parse_layout_scale(value: &str) -> Option<f64> {
    let (numerator, denominator) = value
        .trim()
        .split_once('/')
        .or_else(|| value.trim().split_once(':'))?;
    let numerator = numerator.trim().parse::<f64>().ok()?;
    let denominator = denominator.trim().parse::<f64>().ok()?;
    (numerator.is_finite() && denominator.is_finite() && numerator > 0.0 && denominator > 0.0)
        .then_some(denominator / numerator)
}

/// Maximum candidate lines in each hatch family before clipping.
pub const MAX_HATCH_LINES: usize = 20_000;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
#[error("{field}: {message}")]
pub struct HatchError {
    pub field: &'static str,
    pub message: String,
}

fn hatch_error(field: &'static str, message: &str) -> HatchError {
    HatchError {
        field,
        message: message.to_owned(),
    }
}

fn hatch_line_range(
    loops: &[Vec<Point>],
    angle_deg: f64,
    spacing: f64,
) -> Result<Option<(i64, i64)>, HatchError> {
    if !angle_deg.is_finite() {
        return Err(hatch_error("angle_deg", "must be finite"));
    }
    if !spacing.is_finite() || spacing <= 0.0 {
        return Err(hatch_error("scale", "pitch must be finite and positive"));
    }
    if loops.is_empty() {
        return Ok(None);
    }
    if loops.iter().any(|polygon| {
        polygon.len() < 3
            || polygon
                .iter()
                .flatten()
                .any(|coordinate| !coordinate.is_finite())
    }) {
        return Err(hatch_error(
            "loops",
            "requires at least three finite points per loop",
        ));
    }
    let angle = angle_deg.rem_euclid(360.0).to_radians();
    let normal = [-angle.sin(), angle.cos()];
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for point in loops.iter().flatten() {
        let v = point[0] * normal[0] + point[1] * normal[1];
        if !v.is_finite() {
            return Err(hatch_error("loops", "projected coordinate is out of range"));
        }
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let first = (min_v / spacing).floor();
    let last = (max_v / spacing).ceil();
    if !first.is_finite()
        || !last.is_finite()
        || first < i64::MIN as f64
        || last >= i64::MAX as f64
        || last - first + 1.0 > MAX_HATCH_LINES as f64
    {
        return Err(hatch_error(
            "scale",
            "hatch family exceeds the 20000-line expansion limit",
        ));
    }
    Ok(Some((first as i64, last as i64)))
}

/// Shared strict hatch contract for checking and direct rendering/export.
pub fn validate_hatch(project: &ProjectSource, entity: &Entity) -> Result<(), HatchError> {
    let Entity::Hatch {
        loops,
        pattern,
        angle_deg,
        scale,
        fill,
        ..
    } = entity
    else {
        return Ok(());
    };
    if !matches!(pattern.as_str(), "solid" | "parallel" | "cross") {
        return Err(hatch_error("pattern", "use solid, parallel, or cross"));
    }
    if !fill
        .as_ref()
        .is_some_and(|id| project.styles.colors.contains_key(id))
    {
        return Err(hatch_error("fill", "requires a defined fill color"));
    }
    if loops.is_empty() {
        return Err(hatch_error("loops", "requires at least one loop"));
    }
    if pattern != "solid" {
        hatch_line_range(loops, *angle_deg, *scale)?;
        if pattern == "cross" {
            hatch_line_range(loops, angle_deg.rem_euclid(360.0) + 90.0, *scale)?;
        }
    }
    Ok(())
}

/// Expands a model-space hatch family into even-odd clipped line segments.
/// `spacing` is the perpendicular pitch in model millimetres.
pub fn hatch_line_segments(
    loops: &[Vec<Point>],
    angle_deg: f64,
    spacing: f64,
) -> Result<Vec<(Point, Point)>, HatchError> {
    struct ProjectedEdge {
        left: Point,
        dx: f64,
        dy: f64,
        left_v: f64,
        dv: f64,
        min_v: f64,
        max_v: f64,
    }

    let Some((first, last)) = hatch_line_range(loops, angle_deg, spacing)? else {
        return Ok(Vec::new());
    };
    let angle = angle_deg.rem_euclid(360.0).to_radians();
    let direction = [angle.cos(), angle.sin()];
    let normal = [-direction[1], direction[0]];
    let edge_count: usize = loops
        .iter()
        .filter(|polygon| polygon.len() >= 3)
        .map(Vec::len)
        .sum();
    let mut edges = Vec::with_capacity(edge_count);
    for polygon in loops.iter().filter(|polygon| polygon.len() >= 3) {
        for edge_index in 0..polygon.len() {
            let left = polygon[edge_index];
            let right = polygon[(edge_index + 1) % polygon.len()];
            let left_v = left[0] * normal[0] + left[1] * normal[1];
            let right_v = right[0] * normal[0] + right[1] * normal[1];
            if left_v != right_v {
                edges.push(ProjectedEdge {
                    left,
                    dx: right[0] - left[0],
                    dy: right[1] - left[1],
                    left_v,
                    dv: right_v - left_v,
                    min_v: left_v.min(right_v),
                    max_v: left_v.max(right_v),
                });
            }
        }
    }
    edges.sort_by(|a, b| a.min_v.total_cmp(&b.min_v));
    let mut output = Vec::new();
    let mut intersections = Vec::new();
    for index in first..=last {
        let v = index as f64 * spacing;
        intersections.clear();
        for edge in &edges {
            if edge.min_v > v {
                break;
            }
            if v < edge.max_v {
                let t = (v - edge.left_v) / edge.dv;
                let point = [edge.left[0] + t * edge.dx, edge.left[1] + t * edge.dy];
                intersections.push(point[0] * direction[0] + point[1] * direction[1]);
            }
        }
        intersections.sort_by(f64::total_cmp);
        for pair in intersections.chunks_exact(2) {
            output.push((
                [
                    pair[0] * direction[0] + v * normal[0],
                    pair[0] * direction[1] + v * normal[1],
                ],
                [
                    pair[1] * direction[0] + v * normal[0],
                    pair[1] * direction[1] + v * normal[1],
                ],
            ));
        }
    }
    Ok(output)
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlockDefinitionConfig {
    pub schema_version: String,
    pub name: String,
    #[serde(default)]
    pub base_point: Point,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockDefinition {
    pub id: String,
    pub config: BlockDefinitionConfig,
    pub entities: Vec<EntityRecord>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SheetOrientation {
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Entity {
    Line {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        p1: Point,
        p2: Point,
    },
    Polyline {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        points: Vec<Point>,
        closed: bool,
    },
    Arc {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        center: Point,
        radius: f64,
        start_deg: f64,
        end_deg: f64,
    },
    Circle {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        center: Point,
        radius: f64,
    },
    Ellipse {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        center: Point,
        radius_x: f64,
        radius_y: f64,
        rotation_deg: f64,
        start_deg: f64,
        end_deg: f64,
    },
    Text {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        style: String,
        at: Point,
        rotation_deg: f64,
        #[serde(default)]
        mirror_y: bool,
        #[serde(default, skip_serializing_if = "TextWritingMode::is_horizontal")]
        writing_mode: TextWritingMode,
        value: String,
    },
    Dimension {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        style: String,
        #[serde(default)]
        measurement: Option<Box<DimensionMeasurement>>,
        p1: Point,
        p2: Point,
        offset: f64,
        #[serde(default)]
        text_rotation_deg: f64,
        #[serde(default)]
        text_mirror_y: bool,
        value: Option<String>,
    },
    Point {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        at: Point,
        #[serde(default)]
        temporary: bool,
        #[serde(default)]
        marker_code: Option<u32>,
        #[serde(default)]
        rotation_deg: f64,
        #[serde(default = "default_entity_scale")]
        scale: f64,
    },
    Solid {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        points: Vec<Point>,
        fill: String,
    },
    CurveSolid {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        center: Point,
        radius: f64,
        flatness: f64,
        rotation_deg: f64,
        start_deg: f64,
        end_deg: f64,
        solid_param: f64,
        encoding_code: u16,
        fill: String,
    },
    BlockRef {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        block: String,
        at: Point,
        rotation_deg: f64,
        scale: f64,
        #[serde(default)]
        mirror_x: bool,
        #[serde(default)]
        mirror_y: bool,
    },
    Hatch {
        schema_version: String,
        id: EntityId,
        layer: String,
        #[serde(default)]
        pen: Option<String>,
        loops: Vec<Vec<Point>>,
        pattern: String,
        angle_deg: f64,
        scale: f64,
        #[serde(default)]
        fill: Option<String>,
    },
}

impl Entity {
    #[must_use]
    pub fn id(&self) -> &EntityId {
        match self {
            Self::Line { id, .. }
            | Self::Polyline { id, .. }
            | Self::Arc { id, .. }
            | Self::Circle { id, .. }
            | Self::Ellipse { id, .. }
            | Self::Text { id, .. }
            | Self::Dimension { id, .. }
            | Self::Point { id, .. }
            | Self::Solid { id, .. }
            | Self::CurveSolid { id, .. }
            | Self::BlockRef { id, .. }
            | Self::Hatch { id, .. } => id,
        }
    }

    #[must_use]
    pub fn schema_version(&self) -> &str {
        match self {
            Self::Line { schema_version, .. }
            | Self::Polyline { schema_version, .. }
            | Self::Arc { schema_version, .. }
            | Self::Circle { schema_version, .. }
            | Self::Ellipse { schema_version, .. }
            | Self::Text { schema_version, .. }
            | Self::Dimension { schema_version, .. }
            | Self::Point { schema_version, .. }
            | Self::Solid { schema_version, .. }
            | Self::CurveSolid { schema_version, .. }
            | Self::BlockRef { schema_version, .. }
            | Self::Hatch { schema_version, .. } => schema_version,
        }
    }

    #[must_use]
    pub fn layer(&self) -> &str {
        match self {
            Self::Line { layer, .. }
            | Self::Polyline { layer, .. }
            | Self::Arc { layer, .. }
            | Self::Circle { layer, .. }
            | Self::Ellipse { layer, .. }
            | Self::Text { layer, .. }
            | Self::Dimension { layer, .. }
            | Self::Point { layer, .. }
            | Self::Solid { layer, .. }
            | Self::CurveSolid { layer, .. }
            | Self::BlockRef { layer, .. }
            | Self::Hatch { layer, .. } => layer,
        }
    }

    #[must_use]
    pub fn pen(&self) -> Option<&str> {
        match self {
            Self::Line { pen, .. }
            | Self::Polyline { pen, .. }
            | Self::Arc { pen, .. }
            | Self::Circle { pen, .. }
            | Self::Ellipse { pen, .. }
            | Self::Text { pen, .. }
            | Self::Dimension { pen, .. }
            | Self::Point { pen, .. }
            | Self::BlockRef { pen, .. }
            | Self::Hatch { pen, .. } => pen.as_deref(),
            Self::Solid { pen, .. } | Self::CurveSolid { pen, .. } => pen.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedStroke {
    pub color_rgb: String,
    pub print_color_rgb: String,
    pub line_width_mm: f64,
    pub dash: Vec<f64>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum StyleResolutionError {
    #[error("entity {entity_id:?} references missing layer {layer:?}")]
    MissingLayer { entity_id: String, layer: String },
    #[error("entity {entity_id:?} references missing pen {pen:?}")]
    MissingPen { entity_id: String, pen: String },
    #[error("entity {entity_id:?} references missing color {color:?}")]
    MissingColor { entity_id: String, color: String },
    #[error("entity {entity_id:?} references missing line type {line_type:?}")]
    MissingLineType {
        entity_id: String,
        line_type: String,
    },
}

pub fn resolve_entity_stroke(
    project: &ProjectSource,
    entity: &Entity,
) -> Result<ResolvedStroke, StyleResolutionError> {
    let entity_id = entity.id().as_str();
    let layer = project.layers.layers.get(entity.layer()).ok_or_else(|| {
        StyleResolutionError::MissingLayer {
            entity_id: entity_id.to_owned(),
            layer: entity.layer().to_owned(),
        }
    })?;
    let (color_id, line_type_id, line_width_mm) =
        if let Some(pen_id) = entity.pen() {
            let pen = project.styles.pens.get(pen_id).ok_or_else(|| {
                StyleResolutionError::MissingPen {
                    entity_id: entity_id.to_owned(),
                    pen: pen_id.to_owned(),
                }
            })?;
            (&pen.color, &pen.line_type, pen.line_width)
        } else {
            (&layer.color, &layer.line_type, layer.line_width)
        };
    let color =
        project
            .styles
            .colors
            .get(color_id)
            .ok_or_else(|| StyleResolutionError::MissingColor {
                entity_id: entity_id.to_owned(),
                color: color_id.clone(),
            })?;
    let line_type = project.styles.line_types.get(line_type_id).ok_or_else(|| {
        StyleResolutionError::MissingLineType {
            entity_id: entity_id.to_owned(),
            line_type: line_type_id.clone(),
        }
    })?;
    Ok(ResolvedStroke {
        color_rgb: color.rgb.clone(),
        print_color_rgb: color.print_rgb.clone().unwrap_or_else(|| color.rgb.clone()),
        line_width_mm,
        dash: line_type.dash.clone(),
    })
}

pub fn resolve_print_fill_color(
    project: &ProjectSource,
    entity: &Entity,
    color_id: &str,
) -> Result<String, StyleResolutionError> {
    project
        .styles
        .colors
        .get(color_id)
        .map(|color| color.print_rgb.clone().unwrap_or_else(|| color.rgb.clone()))
        .ok_or_else(|| StyleResolutionError::MissingColor {
            entity_id: entity.id().as_str().to_owned(),
            color: color_id.to_owned(),
        })
}

pub fn resolve_fill_color(
    project: &ProjectSource,
    entity: &Entity,
    color_id: &str,
) -> Result<String, StyleResolutionError> {
    project
        .styles
        .colors
        .get(color_id)
        .map(|color| color.rgb.clone())
        .ok_or_else(|| StyleResolutionError::MissingColor {
            entity_id: entity.id().as_str().to_owned(),
            color: color_id.to_owned(),
        })
}

fn default_entity_scale() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    pub min: Point,
    pub max: Point,
}

impl BBox {
    pub fn from_points(points: &[Point]) -> Option<Self> {
        Self::from_point_iter(points.iter().copied())
    }

    pub fn from_point_iter(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        let mut iter = points.into_iter();
        let first = iter.next()?;
        if !point_is_finite(first) {
            return None;
        }

        let mut bbox = Self {
            min: first,
            max: first,
        };
        for point in iter {
            if !point_is_finite(point) {
                return None;
            }
            bbox.min[0] = bbox.min[0].min(point[0]);
            bbox.min[1] = bbox.min[1].min(point[1]);
            bbox.max[0] = bbox.max[0].max(point[0]);
            bbox.max[1] = bbox.max[1].max(point[1]);
        }
        Some(bbox)
    }

    pub fn from_center_radius(center: Point, radius: f64) -> Option<Self> {
        if !point_is_finite(center) || !radius.is_finite() || radius <= 0.0 {
            return None;
        }
        Some(Self {
            min: [center[0] - radius, center[1] - radius],
            max: [center[0] + radius, center[1] + radius],
        })
    }

    #[must_use]
    pub fn width(&self) -> f64 {
        self.max[0] - self.min[0]
    }

    #[must_use]
    pub fn height(&self) -> f64 {
        self.max[1] - self.min[1]
    }

    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self {
            min: [self.min[0].min(other.min[0]), self.min[1].min(other.min[1])],
            max: [self.max[0].max(other.max[0]), self.max[1].max(other.max[1])],
        }
    }
}

#[must_use]
pub fn bbox_svg_view_box(bbox: BBox) -> (f64, f64, f64, f64) {
    let largest = bbox.width().max(bbox.height());
    let padding = 100.0_f64.max(largest * 0.05);
    (
        bbox.min[0] - padding,
        -bbox.max[1] - padding,
        bbox.width() + (padding * 2.0),
        bbox.height() + (padding * 2.0),
    )
}

#[must_use]
pub fn rotate_point_deg(point: Point, origin: Point, rotation_deg: f64) -> Point {
    let (sin, cos) = rotation_deg.to_radians().sin_cos();
    let dx = point[0] - origin[0];
    let dy = point[1] - origin[1];
    [
        origin[0] + (dx * cos) - (dy * sin),
        origin[1] + (dx * sin) + (dy * cos),
    ]
}

pub fn entity_bbox(entity: &Entity) -> Option<BBox> {
    match entity {
        Entity::Line { p1, p2, .. } => BBox::from_points(&[*p1, *p2]),
        Entity::Dimension {
            measurement,
            p1,
            p2,
            offset,
            ..
        } => {
            if !offset.is_finite() {
                return None;
            }
            let mut points = vec![*p1, *p2];
            if measurement.is_none() {
                if let Some((d1, d2)) = dimension_offset_segment(*p1, *p2, *offset) {
                    points.extend_from_slice(&[d1, d2]);
                }
            } else if let Some(measurement) = measurement.as_deref() {
                match measurement {
                    DimensionMeasurement::Aligned { first, second }
                    | DimensionMeasurement::Horizontal { first, second }
                    | DimensionMeasurement::Vertical { first, second }
                    | DimensionMeasurement::Radius {
                        center: first,
                        rim: second,
                    }
                    | DimensionMeasurement::Diameter {
                        center: first,
                        rim: second,
                    } => {
                        for anchor in [first, second] {
                            if let DimensionAnchor::Fixed { point } = anchor {
                                points.push(*point);
                            }
                        }
                    }
                    DimensionMeasurement::Angle {
                        vertex,
                        first,
                        second,
                    } => {
                        for anchor in [vertex, first, second] {
                            if let DimensionAnchor::Fixed { point } = anchor {
                                points.push(*point);
                            }
                        }
                    }
                    DimensionMeasurement::AngleLines {
                        first_start,
                        first_end,
                        second_start,
                        second_end,
                    } => {
                        for anchor in [first_start, first_end, second_start, second_end] {
                            if let DimensionAnchor::Fixed { point } = anchor {
                                points.push(*point);
                            }
                        }
                    }
                }
            }
            BBox::from_points(&points)
        }
        Entity::Polyline { points, .. } => BBox::from_points(points),
        Entity::Arc {
            center,
            radius,
            start_deg,
            end_deg,
            ..
        } => ellipse_bbox(*center, *radius, *radius, 0.0, *start_deg, *end_deg),
        Entity::Circle { center, radius, .. } => BBox::from_center_radius(*center, *radius),
        Entity::Ellipse {
            center,
            radius_x,
            radius_y,
            rotation_deg,
            start_deg,
            end_deg,
            ..
        } => ellipse_bbox(
            *center,
            *radius_x,
            *radius_y,
            *rotation_deg,
            *start_deg,
            *end_deg,
        ),
        Entity::Solid { points, .. } => BBox::from_points(points),
        Entity::CurveSolid {
            center,
            radius,
            flatness,
            rotation_deg,
            start_deg,
            end_deg,
            solid_param,
            ..
        } => {
            let rx = radius.abs();
            let ry = rx * flatness.abs();
            let outer = ellipse_bbox(*center, rx, ry, *rotation_deg, *start_deg, *end_deg)?;
            if !solid_param.is_finite() {
                return None;
            }
            let full = (*end_deg - *start_deg).abs() >= 360.0 - 1e-9;
            if full {
                Some(outer)
            } else if *solid_param > 0.0 && *solid_param < rx {
                let inner_ry = ry * (*solid_param / rx);
                let inner = ellipse_bbox(
                    *center,
                    *solid_param,
                    inner_ry,
                    *rotation_deg,
                    *start_deg,
                    *end_deg,
                )?;
                Some(outer.union(inner))
            } else {
                Some(outer.union(BBox::from_points(&[*center])?))
            }
        }
        Entity::Text { at, .. } => BBox::from_points(&[*at]),
        Entity::Point { at, scale, .. } => {
            let radius = 2.5 * scale.abs();
            BBox::from_points(&[
                [at[0] - radius, at[1] - radius],
                [at[0] + radius, at[1] + radius],
            ])
        }
        Entity::BlockRef { at, scale, .. } => {
            let radius = 2.5 * scale.abs();
            BBox::from_points(&[
                [at[0] - radius, at[1] - radius],
                [at[0] + radius, at[1] + radius],
            ])
        }
        Entity::Hatch { loops, .. } => BBox::from_point_iter(
            loops
                .iter()
                .flat_map(|loop_points| loop_points.iter().copied()),
        ),
    }
}

/// Offsets a dimension segment along its signed unit normal. Keeping this
/// geometry in the model prevents render and diff implementations diverging.
#[must_use]
pub fn dimension_offset_segment(p1: Point, p2: Point, offset: f64) -> Option<(Point, Point)> {
    if !point_is_finite(p1) || !point_is_finite(p2) || !offset.is_finite() {
        return None;
    }
    let dx = p2[0] - p1[0];
    let dy = p2[1] - p1[1];
    let length = (dx * dx + dy * dy).sqrt();
    if length <= f64::EPSILON {
        return None;
    }
    let normal = [-dy / length, dx / length];
    let delta = [normal[0] * offset, normal[1] * offset];
    Some((
        [p1[0] + delta[0], p1[1] + delta[1]],
        [p2[0] + delta[0], p2[1] + delta[1]],
    ))
}

/// Returns a point on an ellipse where `parameter_deg` is measured in the
/// ellipse's unrotated local coordinate system.
#[must_use]
pub fn ellipse_point(
    center: Point,
    radius_x: f64,
    radius_y: f64,
    rotation_deg: f64,
    parameter_deg: f64,
) -> Point {
    let parameter = parameter_deg.to_radians();
    let rotation = rotation_deg.to_radians();
    let local_x = radius_x * parameter.cos();
    let local_y = radius_y * parameter.sin();
    [
        center[0] + local_x * rotation.cos() - local_y * rotation.sin(),
        center[1] + local_x * rotation.sin() + local_y * rotation.cos(),
    ]
}

/// Computes the exact axis-aligned bounds for a rotated ellipse arc by adding
/// every derivative extremum that falls inside the signed parameter sweep.
#[must_use]
pub fn ellipse_bbox(
    center: Point,
    radius_x: f64,
    radius_y: f64,
    rotation_deg: f64,
    start_deg: f64,
    end_deg: f64,
) -> Option<BBox> {
    if !point_is_finite(center)
        || !radius_x.is_finite()
        || !radius_y.is_finite()
        || !rotation_deg.is_finite()
        || !start_deg.is_finite()
        || !end_deg.is_finite()
        || radius_x <= 0.0
        || radius_y <= 0.0
        || (end_deg - start_deg).abs() <= f64::EPSILON
    {
        return None;
    }

    let rotation = rotation_deg.to_radians();
    let x_extreme = (-radius_y * rotation.sin()).atan2(radius_x * rotation.cos());
    let y_extreme = (radius_y * rotation.cos()).atan2(radius_x * rotation.sin());
    let candidates = [
        start_deg,
        end_deg,
        x_extreme.to_degrees(),
        x_extreme.to_degrees() + 180.0,
        y_extreme.to_degrees(),
        y_extreme.to_degrees() + 180.0,
    ];
    let points = candidates
        .into_iter()
        .filter(|parameter| angle_is_on_sweep(*parameter, start_deg, end_deg))
        .map(|parameter| ellipse_point(center, radius_x, radius_y, rotation_deg, parameter))
        .collect::<Vec<_>>();
    BBox::from_points(&points)
}

fn angle_is_on_sweep(candidate_deg: f64, start_deg: f64, end_deg: f64) -> bool {
    const ANGLE_EPSILON_DEG: f64 = 1e-9;

    let sweep = end_deg - start_deg;
    if sweep.abs() >= 360.0 - ANGLE_EPSILON_DEG {
        return true;
    }
    if sweep > 0.0 {
        (candidate_deg - start_deg).rem_euclid(360.0) <= sweep + ANGLE_EPSILON_DEG
    } else {
        (start_deg - candidate_deg).rem_euclid(360.0) <= -sweep + ANGLE_EPSILON_DEG
    }
}

fn point_is_finite(point: Point) -> bool {
    point[0].is_finite() && point[1].is_finite()
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntityRecord {
    pub line: usize,
    pub entity: Entity,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawingSource {
    pub name: String,
    pub layouts: LayoutsConfig,
    pub entities: Vec<EntityRecord>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectSource {
    pub root: PathBuf,
    pub project: ProjectConfig,
    pub layers: LayerRules,
    pub styles: StyleRules,
    pub blocks: BTreeMap<String, BlockDefinition>,
    pub drawings: Vec<DrawingSource>,
}

pub fn load_project(root: impl AsRef<Path>) -> ModelResult<ProjectSource> {
    let root = root.as_ref();
    let project_path = root.join("cad.project.toml");
    let layers_path = root.join("rules/layers.toml");
    let styles_path = root.join("rules/styles.toml");

    let project: ProjectConfig = read_toml(root, &project_path)?;
    ensure_schema(&project_path, None, &project.schema_version)?;

    let layers = read_toml(root, &layers_path)?;
    let styles = read_toml(root, &styles_path)?;
    let blocks = read_blocks(root)?;
    let drawings = read_drawings(root)?;

    Ok(ProjectSource {
        root: root.to_path_buf(),
        project,
        layers,
        styles,
        blocks,
        drawings,
    })
}

#[must_use]
pub fn format_decimal_mm(value: f64) -> String {
    let rounded = (value * 1000.0).round() / 1000.0;
    let mut text = format!("{rounded:.3}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        return "0".to_owned();
    }
    text
}

fn read_drawings(root: &Path) -> ModelResult<Vec<DrawingSource>> {
    let drawings_dir = root.join("drawings");
    let mut entries = fs::read_dir(&drawings_dir)
        .map_err(|source| ModelError::ListDir {
            path: drawings_dir.clone(),
            source,
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|source| ModelError::ListDir {
            path: drawings_dir.clone(),
            source,
        })?;

    entries.sort_by_key(|entry| entry.file_name());

    entries
        .into_iter()
        .filter_map(|entry| match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => Some(Ok(entry)),
            Ok(file_type) if file_type.is_symlink() => Some(Err(ModelError::UnsafeSourcePath {
                path: entry.path(),
                reason: "drawing directories may not be symlinks".to_owned(),
            })),
            Ok(_) => None,
            Err(source) => Some(Err(ModelError::ListDir {
                path: drawings_dir.clone(),
                source,
            })),
        })
        .map(|entry| {
            let entry = entry?;
            let drawing_dir = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let entities_path = drawing_dir.join("entities.ndjson");
            let layouts_path = drawing_dir.join("layouts.toml");
            let layouts: LayoutsConfig = read_toml(root, &layouts_path)?;
            ensure_schema(&layouts_path, None, &layouts.schema_version)?;
            let entities = read_entities(root, &entities_path)?;

            Ok(DrawingSource {
                name,
                layouts,
                entities,
            })
        })
        .collect()
}

fn read_blocks(root: &Path) -> ModelResult<BTreeMap<String, BlockDefinition>> {
    let blocks_dir = root.join("blocks");
    if !blocks_dir.exists() {
        return Ok(BTreeMap::new());
    }
    let mut entries = fs::read_dir(&blocks_dir)
        .map_err(|source| ModelError::ListDir {
            path: blocks_dir.clone(),
            source,
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|source| ModelError::ListDir {
            path: blocks_dir.clone(),
            source,
        })?;
    entries.sort_by_key(|entry| entry.file_name());
    entries
        .into_iter()
        .filter_map(|entry| match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => {
                let path = entry.path();
                let has_definition = path.join("definition.toml").exists();
                let has_entities = path.join("entities.ndjson").exists();
                if !has_definition && !has_entities {
                    None
                } else {
                    Some(Ok(entry))
                }
            }
            Ok(file_type) if file_type.is_symlink() => Some(Err(ModelError::UnsafeSourcePath {
                path: entry.path(),
                reason: "block directories may not be symlinks".to_owned(),
            })),
            Ok(_) => None,
            Err(source) => Some(Err(ModelError::ListDir {
                path: blocks_dir.clone(),
                source,
            })),
        })
        .map(|entry| {
            let entry = entry?;
            let block_dir = entry.path();
            let id = entry.file_name().to_string_lossy().into_owned();
            let definition_path = block_dir.join("definition.toml");
            let entities_path = block_dir.join("entities.ndjson");
            let config: BlockDefinitionConfig = read_toml(root, &definition_path)?;
            ensure_schema(&definition_path, None, &config.schema_version)?;
            let entities = read_entities(root, &entities_path)?;
            Ok((
                id.clone(),
                BlockDefinition {
                    id,
                    config,
                    entities,
                },
            ))
        })
        .collect()
}

fn read_toml<T>(root: &Path, path: &Path) -> ModelResult<T>
where
    T: for<'de> Deserialize<'de>,
{
    let text = read_canonical_source(root, path)?;
    toml::from_str(&text).map_err(|source| ModelError::Toml {
        path: path.to_path_buf(),
        source,
    })
}

fn read_entities(root: &Path, path: &Path) -> ModelResult<Vec<EntityRecord>> {
    let text = read_canonical_source(root, path)?;

    text.lines()
        .enumerate()
        .map(|(index, line)| {
            let line_number = index + 1;
            if line.trim().is_empty() {
                return Err(ModelError::EmptyNdjsonLine {
                    path: path.to_path_buf(),
                    line: line_number,
                });
            }

            let entity: Entity =
                serde_json::from_str(line).map_err(|source| ModelError::Ndjson {
                    path: path.to_path_buf(),
                    line: line_number,
                    source,
                })?;
            ensure_schema(path, Some(line_number), entity.schema_version())?;
            Ok(EntityRecord {
                line: line_number,
                entity,
            })
        })
        .collect()
}

fn read_canonical_source(root: &Path, path: &Path) -> ModelResult<String> {
    let bytes = read_canonical_source_bytes(root, path)?;
    String::from_utf8(bytes).map_err(|source| ModelError::Read {
        path: path.to_path_buf(),
        source: std::io::Error::new(std::io::ErrorKind::InvalidData, source),
    })
}

fn read_canonical_source_bytes(root: &Path, path: &Path) -> ModelResult<Vec<u8>> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| ModelError::UnsafeSourcePath {
            path: path.to_path_buf(),
            reason: "path is outside the project root".to_owned(),
        })?;
    if classify_project_source_path(relative).is_none() {
        return Err(ModelError::UnsafeSourcePath {
            path: path.to_path_buf(),
            reason: "path is not a canonical project source".to_owned(),
        });
    }

    read_project_contained_bytes(root, path)
}

fn read_jww_interop_source_bytes(root: &Path, relative: &Path) -> ModelResult<Vec<u8>> {
    if !matches!(
        relative.to_str(),
        Some(
            JWW_ORIGINAL_RELATIVE_PATH | JWW_PRESERVATION_RELATIVE_PATH | JWW_RECORDS_RELATIVE_PATH
        )
    ) {
        return Err(ModelError::UnsafeSourcePath {
            path: root.join(relative),
            reason: "path is not an allowed JWW interoperability file".to_owned(),
        });
    }
    read_project_contained_bytes(root, &root.join(relative))
}

fn read_project_contained_bytes(root: &Path, path: &Path) -> ModelResult<Vec<u8>> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| ModelError::UnsafeSourcePath {
            path: path.to_path_buf(),
            reason: "path is outside the project root".to_owned(),
        })?;

    let canonical_root = fs::canonicalize(root).map_err(|source| ModelError::Read {
        path: root.to_path_buf(),
        source,
    })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        let metadata = fs::symlink_metadata(&current).map_err(|source| ModelError::Read {
            path: current.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() {
            return Err(ModelError::UnsafeSourcePath {
                path: current,
                reason: "symlinks are not allowed in canonical source paths".to_owned(),
            });
        }
    }
    let canonical_parent =
        fs::canonicalize(path.parent().unwrap_or(root)).map_err(|source| ModelError::Read {
            path: path.parent().unwrap_or(root).to_path_buf(),
            source,
        })?;
    if !canonical_parent.starts_with(&canonical_root) {
        return Err(ModelError::UnsafeSourcePath {
            path: path.to_path_buf(),
            reason: "resolved parent escapes the project root".to_owned(),
        });
    }

    fs::read(path).map_err(|source| ModelError::Read {
        path: path.to_path_buf(),
        source,
    })
}

fn ensure_schema(path: &Path, line: Option<usize>, found: &str) -> ModelResult<()> {
    if found == CURRENT_SCHEMA_VERSION {
        return Ok(());
    }
    Err(ModelError::UnsupportedSchema {
        path: path.to_path_buf(),
        line,
        found: found.to_owned(),
        expected: CURRENT_SCHEMA_VERSION,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_only_canonical_project_sources() {
        assert_eq!(
            classify_project_source_path(Path::new("cad.project.toml")),
            Some(ProjectSourceKind::Project)
        );
        assert_eq!(
            classify_project_source_path(Path::new("drawings/plan/layouts.toml")),
            Some(ProjectSourceKind::Layout)
        );
        assert_eq!(
            classify_project_source_path(Path::new("blocks/door/entities.ndjson")),
            Some(ProjectSourceKind::BlockEntities)
        );
        assert_eq!(
            classify_project_source_path(Path::new("interop/jww/original.jww")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("interop/jww/preservation.toml")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("interop/jww/records.ndjson")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("interop/jww/extra.bin")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("drawings/plan/sheet.toml")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("build/.cad-history/index.json")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("drawings/plan/entities.ndjson.swp")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("drawings/../../entities.ndjson")),
            None
        );
        assert_eq!(
            classify_project_source_path(Path::new("./cad.project.toml")),
            None
        );
    }

    #[test]
    fn source_manifest_excludes_generated_and_obsolete_files() {
        let temp = minimal_project();
        write(
            temp.path().join("drawings/plan_1f/sheet.toml"),
            "this is not valid TOML",
        )
        .expect("obsolete fixture");
        load_project(temp.path()).expect("schema 0.3 should use layouts.toml only");
        create_dir_all(temp.path().join("build/.cad-history")).expect("history directory");
        write(temp.path().join("build/.cad-history/index.json"), "{}").expect("history fixture");
        create_dir_all(temp.path().join("interop/jww")).expect("interop directory");
        write(temp.path().join(JWW_ORIGINAL_RELATIVE_PATH), b"original").expect("original");
        write(
            temp.path().join(JWW_PRESERVATION_RELATIVE_PATH),
            "schema_version = \"0.1\"\n",
        )
        .expect("preservation fixture");

        let manifest = source_manifest(temp.path()).expect("manifest should load");
        let selected =
            source_manifest_for(temp.path(), |path| path == Path::new("rules/layers.toml"))
                .unwrap();
        assert_eq!(
            selected,
            manifest
                .iter()
                .filter(|file| file.relative_path == "rules/layers.toml")
                .cloned()
                .collect::<Vec<_>>()
        );
        let paths = manifest
            .into_iter()
            .map(|file| file.relative_path)
            .collect::<Vec<_>>();
        assert!(paths.contains(&"cad.project.toml".to_owned()));
        assert!(paths.contains(&"drawings/plan_1f/layouts.toml".to_owned()));
        assert!(!paths.iter().any(|path| path.ends_with("sheet.toml")));
        assert!(!paths.iter().any(|path| path.starts_with("interop/")));
        assert!(!paths.iter().any(|path| path.starts_with("build/")));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_canonical_source_files() {
        use std::os::unix::fs::symlink;

        for relative in [
            "cad.project.toml",
            "rules/layers.toml",
            "rules/styles.toml",
            "drawings/plan_1f/layouts.toml",
            "drawings/plan_1f/entities.ndjson",
        ] {
            let temp = minimal_project();
            let source = temp.path().join(relative);
            let outside = temp.path().join("outside-source");
            std::fs::rename(&source, &outside).expect("source should move outside canonical path");
            symlink(&outside, &source).expect("source symlink should be created");

            let error = load_project(temp.path()).expect_err("source symlink must fail closed");
            assert!(matches!(error, ModelError::UnsafeSourcePath { .. }));
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_drawing_and_block_directories() {
        use std::os::unix::fs::symlink;

        let drawing_project = minimal_project();
        let drawing = drawing_project.path().join("drawings/plan_1f");
        let outside_drawing = drawing_project.path().join("outside-drawing");
        std::fs::rename(&drawing, &outside_drawing).expect("drawing should move");
        symlink(&outside_drawing, &drawing).expect("drawing symlink should be created");
        assert!(matches!(
            load_project(drawing_project.path()),
            Err(ModelError::UnsafeSourcePath { .. })
        ));

        let block_project = minimal_project();
        let outside_block = block_project.path().join("outside-block");
        create_dir_all(&outside_block).expect("outside block directory");
        write(
            outside_block.join("definition.toml"),
            "schema_version = \"0.3\"\nname = \"fixture\"\nbase_point = [0.0, 0.0]\n",
        )
        .expect("block definition");
        write(outside_block.join("entities.ndjson"), "").expect("block entities");
        create_dir_all(block_project.path().join("blocks")).expect("blocks directory");
        symlink(&outside_block, block_project.path().join("blocks/fixture"))
            .expect("block symlink should be created");
        assert!(matches!(
            load_project(block_project.path()),
            Err(ModelError::UnsafeSourcePath { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn source_manifest_rejects_symlinked_canonical_sources() {
        use std::os::unix::fs::symlink;

        let temp = minimal_project();
        let source = temp.path().join("drawings/plan_1f/layouts.toml");
        let outside = temp.path().join("outside-layouts.toml");
        std::fs::rename(&source, &outside).expect("layout should move");
        symlink(&outside, &source).expect("layout symlink should be created");

        assert!(matches!(
            source_manifest(temp.path()),
            Err(ModelError::UnsafeSourcePath { .. })
        ));
        assert!(matches!(
            source_manifest_for(temp.path(), |_| false),
            Err(ModelError::UnsafeSourcePath { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn jww_preservation_reader_rejects_symlinked_interop_directory() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().expect("tempdir");
        let project = temp.path().join("project");
        let outside = temp.path().join("outside-jww");
        create_dir_all(project.join("interop")).expect("interop directory");
        create_dir_all(&outside).expect("outside directory");
        write(
            outside.join("preservation.toml"),
            "schema_version = \"0.1\"\n",
        )
        .expect("outside manifest");
        symlink(&outside, project.join("interop/jww")).expect("interop symlink");

        assert!(matches!(
            load_jww_preservation_manifest(&project),
            Err(ModelError::UnsafeSourcePath { .. })
        ));
    }

    #[test]
    fn verified_jww_snapshot_supports_exact_only_and_detects_source_races() {
        let temp = minimal_project();
        create_dir_all(temp.path().join("interop/jww")).expect("interop directory");
        let original = b"exact original bytes";
        write(temp.path().join(JWW_ORIGINAL_RELATIVE_PATH), original).expect("original");
        write(
            temp.path().join(JWW_PRESERVATION_RELATIVE_PATH),
            format!(
                concat!(
                    "schema_version = \"0.1\"\n",
                    "state = \"preserved_read_only\"\n",
                    "drawing_name = \"plan_1f\"\n",
                    "original_relative_path = \"interop/jww/original.jww\"\n",
                    "original_blake3 = \"{}\"\n",
                    "original_sha256 = \"{}\"\n",
                    "edit_capability = \"exact_only\"\n",
                ),
                blake3::hash(original).to_hex(),
                format!("{:x}", Sha256::digest(original)),
            ),
        )
        .expect("manifest");

        let snapshot = verified_jww_preservation_snapshot(temp.path())
            .expect("snapshot")
            .expect("provenance");
        assert_eq!(snapshot.original_bytes, original);
        assert!(snapshot.record_provenance_bytes.is_none());

        let entities = temp.path().join("drawings/plan_1f/entities.ndjson");
        let error = verified_jww_preservation_snapshot_with_hook(temp.path(), || {
            write(&entities, "").expect("mutate canonical source");
        })
        .expect_err("source mutation must invalidate the snapshot");
        assert!(matches!(error, ModelError::JwwPreservation { .. }));
    }
    use std::fs::{create_dir_all, write};

    #[test]
    fn layouts_toml_is_required_for_each_drawing() {
        let temp = minimal_project();
        std::fs::remove_file(temp.path().join("drawings/plan_1f/layouts.toml"))
            .expect("layouts file");

        let error = load_project(temp.path()).expect_err("missing layouts must fail");

        assert!(matches!(error, ModelError::Read { .. }));
    }

    #[test]
    fn rejects_invalid_toml() {
        let temp = minimal_project();
        write(
            temp.path().join("drawings/plan_1f/layouts.toml"),
            "schema_version = ",
        )
        .expect("fixture should be writable");

        let error = load_project(temp.path()).expect_err("invalid TOML should fail");

        assert!(matches!(error, ModelError::Toml { .. }));
    }

    #[test]
    fn rejects_unknown_project_schema() {
        let temp = minimal_project();
        write(
            temp.path().join("cad.project.toml"),
            "schema_version = \"9.9\"\nname = \"bad\"\n",
        )
        .expect("fixture should be writable");

        let error = load_project(temp.path()).expect_err("unknown schema should fail");

        assert!(matches!(
            error,
            ModelError::UnsupportedSchema { line: None, .. }
        ));
    }

    #[test]
    fn rejects_unknown_entity_schema() {
        let temp = minimal_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            r#"{"schema_version":"9.9","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[0.0,0.0],"p2":[910.0,0.0]}"#,
        )
        .expect("fixture should be writable");

        let error = load_project(temp.path()).expect_err("unknown entity schema should fail");

        assert!(matches!(
            error,
            ModelError::UnsupportedSchema { line: Some(1), .. }
        ));
    }

    #[test]
    fn rejects_invalid_entity_id() {
        let error = EntityId::parse("bad_01JZ0000000000000000000000")
            .expect_err("non entity prefix should fail");

        assert!(matches!(error, ModelError::InvalidEntityId { .. }));
    }

    #[test]
    fn fixes_decimal_format_snapshot() {
        insta::assert_snapshot!(
            [
                format_decimal_mm(1.2344),
                format_decimal_mm(1.2345),
                format_decimal_mm(10.0),
                format_decimal_mm(-0.0004),
            ]
            .join("\n"),
            @"
1.234
1.235
10
0
"
        );
    }

    #[test]
    fn computes_entity_bbox() {
        let entity: Entity = serde_json::from_str(
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[-1.0,2.0],"p2":[3.0,-4.0]}"#,
        )
        .expect("line should parse");

        let bbox = entity_bbox(&entity).expect("line should have bbox");

        assert_eq!(bbox.min, [-1.0, -4.0]);
        assert_eq!(bbox.max, [3.0, 2.0]);
    }

    #[test]
    fn computes_rotated_ellipse_and_arc_bbox() {
        let full = ellipse_bbox([10.0, 20.0], 4.0, 2.0, 90.0, 0.0, 360.0)
            .expect("full ellipse should have bbox");
        assert!((full.min[0] - 8.0).abs() < 1e-9);
        assert!((full.max[0] - 12.0).abs() < 1e-9);
        assert!((full.min[1] - 16.0).abs() < 1e-9);
        assert!((full.max[1] - 24.0).abs() < 1e-9);

        let quarter = ellipse_bbox([0.0, 0.0], 4.0, 2.0, 0.0, 0.0, 90.0)
            .expect("ellipse arc should have bbox");
        assert!(quarter.min[0].abs() < 1e-9);
        assert!(quarter.min[1].abs() < 1e-9);
        assert!((quarter.max[0] - 4.0).abs() < 1e-9);
        assert!((quarter.max[1] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn circular_arc_bounds_follow_signed_sweep_and_cross_zero() {
        for (start, end, expected_min, expected_max) in [
            (0.0, 90.0, [0.0, 0.0], [10.0, 10.0]),
            (90.0, 0.0, [0.0, 0.0], [10.0, 10.0]),
            (
                350.0,
                370.0,
                [
                    10.0 * 10_f64.to_radians().cos(),
                    -10.0 * 10_f64.to_radians().sin(),
                ],
                [10.0, 10.0 * 10_f64.to_radians().sin()],
            ),
            (
                10.0,
                -10.0,
                [
                    10.0 * 10_f64.to_radians().cos(),
                    -10.0 * 10_f64.to_radians().sin(),
                ],
                [10.0, 10.0 * 10_f64.to_radians().sin()],
            ),
            (30.0, 390.0, [-10.0, -10.0], [10.0, 10.0]),
        ] {
            let entity: Entity = serde_json::from_value(serde_json::json!({
                "schema_version":"0.3", "id":"ent_01JZ0000000000000000000000",
                "type":"arc", "layer":"0-1", "center":[0,0], "radius":10,
                "start_deg":start, "end_deg":end
            }))
            .unwrap();
            let bbox = entity_bbox(&entity).unwrap();
            for axis in 0..2 {
                assert!((bbox.min[axis] - expected_min[axis]).abs() < 1e-9);
                assert!((bbox.max[axis] - expected_max[axis]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn shallow_large_radius_arc_has_local_bounds() {
        let bbox = ellipse_bbox(
            [0.0, -17_000_000.0],
            17_000_000.0,
            17_000_000.0,
            0.0,
            90.0,
            90.0005,
        )
        .unwrap();
        assert!(bbox.width() > 148.0 && bbox.width() < 149.0);
        assert!(bbox.height() < 0.001);
        assert!(ellipse_bbox([0.0, 0.0], 10.0, 10.0, 0.0, 90.0, 90.0).is_none());
    }

    #[test]
    fn resolves_layer_and_entity_pen_styles_through_one_contract() {
        let temp = minimal_project();
        let mut project = load_project(temp.path()).expect("project should load");
        project.styles.colors.insert(
            "red".to_owned(),
            ColorDef {
                rgb: "#FF0000".to_owned(),
                print_rgb: Some("#AA0000".to_owned()),
                print_width: 0.35,
            },
        );
        project.styles.line_types.insert(
            "dash".to_owned(),
            LineTypeDef {
                dash: vec![12.0, 6.0],
            },
        );
        project.styles.pens.insert(
            "red_dash".to_owned(),
            PenStyleDef {
                color: "red".to_owned(),
                line_type: "dash".to_owned(),
                line_width: 0.5,
            },
        );
        let mut entity = project.drawings[0].entities[0].entity.clone();
        let Entity::Line { pen, .. } = &mut entity else {
            panic!("fixture should be a line");
        };
        *pen = Some("red_dash".to_owned());

        assert_eq!(
            resolve_entity_stroke(&project, &entity).expect("style should resolve"),
            ResolvedStroke {
                color_rgb: "#FF0000".to_owned(),
                print_color_rgb: "#AA0000".to_owned(),
                line_width_mm: 0.5,
                dash: vec![12.0, 6.0],
            }
        );
    }

    #[test]
    fn hatch_lines_are_even_odd_clipped_and_support_holes() {
        let loops = vec![
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]],
        ];
        let lines = hatch_line_segments(&loops, 0.0, 5.0).expect("hatch lines");
        assert!(lines.contains(&([0.0, 5.0], [4.0, 5.0])));
        assert!(lines.contains(&([6.0, 5.0], [10.0, 5.0])));
        assert!(hatch_line_segments(&loops, 0.0, 0.0).is_err());
        assert!(hatch_line_segments(&[], 0.0, 1.0).unwrap().is_empty());
        let boundary = vec![vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 19_999.0],
            [0.0, 19_999.0],
        ]];
        assert!(hatch_line_segments(&boundary, 0.0, 1.0).is_ok());
        assert_eq!(
            hatch_line_segments(&boundary, 0.0, 0.5).unwrap_err().field,
            "scale"
        );
        assert!(hatch_line_segments(&boundary, 0.0, f64::MIN_POSITIVE).is_err());
    }

    fn minimal_project() -> tempfile::TempDir {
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
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[0.0,0.0],"p2":[910.0,0.0]}"#,
        )
        .expect("entities NDJSON should be writable");

        temp
    }
}
