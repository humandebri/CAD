//! Project and drawing template creation, duplication, and atomic publication.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectTemplateRequest {
    pub parent_dir: String,
    pub folder_name: String,
    pub project_name: String,
    pub drawing: String,
    pub paper: String,
    pub orientation: cad_model::SheetOrientation,
    pub scale_denominator: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrawingTemplateRequest {
    pub project_path: String,
    pub drawing: String,
    pub paper: String,
    pub orientation: cad_model::SheetOrientation,
    pub scale_denominator: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateDrawingRequest {
    pub project_path: String,
    pub source_drawing: String,
    pub drawing: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectMutationResult {
    pub project_path: String,
    pub drawing: String,
    pub changed_files: Vec<String>,
}

pub fn create_project(request: &ProjectTemplateRequest) -> EditResult<ProjectMutationResult> {
    validate_source_component(&request.folder_name, "project folder")?;
    validate_drawing_name(&request.drawing)?;
    validate_template(&request.paper, request.scale_denominator)?;
    if request.project_name.trim().is_empty() {
        return Err(EditError::InvalidEntity(
            "project name must not be empty".to_owned(),
        ));
    }
    let parent = fs::canonicalize(&request.parent_dir).map_err(|source| EditError::Read {
        path: PathBuf::from(&request.parent_dir),
        source,
    })?;
    let destination = parent.join(&request.folder_name);
    if destination.exists() {
        return Err(EditError::RevisionConflict);
    }
    let staging = tempfile::Builder::new()
        .prefix(".cad-project-")
        .tempdir_in(&parent)
        .map_err(|source| EditError::Write {
            path: parent.clone(),
            source,
        })?;
    fs::create_dir_all(staging.path().join("rules")).map_err(|source| EditError::Write {
        path: staging.path().join("rules"),
        source,
    })?;
    fs::create_dir_all(staging.path().join("drawings").join(&request.drawing)).map_err(
        |source| EditError::Write {
            path: staging.path().join("drawings").join(&request.drawing),
            source,
        },
    )?;
    fs::create_dir_all(staging.path().join("build")).map_err(|source| EditError::Write {
        path: staging.path().join("build"),
        source,
    })?;
    let project = cad_model::ProjectConfig {
        schema_version: cad_model::CURRENT_SCHEMA_VERSION.to_owned(),
        name: request.project_name.trim().to_owned(),
    };
    write_toml(&staging.path().join("cad.project.toml"), &project)?;
    write_toml(
        &staging.path().join("rules/layers.toml"),
        &default_layers(request.scale_denominator),
    )?;
    write_toml(
        &staging.path().join("rules/styles.toml"),
        &default_styles(request.scale_denominator),
    )?;
    write_drawing_template(
        staging.path(),
        &request.drawing,
        &request.paper,
        request.orientation.clone(),
        request.scale_denominator,
        "",
    )?;
    validate_project_for_publish(staging.path())?;
    publish_directory_no_replace(staging.path(), &destination)?;
    Ok(ProjectMutationResult {
        project_path: destination.to_string_lossy().into_owned(),
        drawing: request.drawing.clone(),
        changed_files: vec![
            "cad.project.toml".to_owned(),
            "rules/layers.toml".to_owned(),
            "rules/styles.toml".to_owned(),
            format!("drawings/{}/layouts.toml", request.drawing),
            format!("drawings/{}/entities.ndjson", request.drawing),
        ],
    })
}

pub fn add_drawing(request: &DrawingTemplateRequest) -> EditResult<ProjectMutationResult> {
    validate_drawing_name(&request.drawing)?;
    validate_template(&request.paper, request.scale_denominator)?;
    publish_drawing(
        Path::new(&request.project_path),
        &request.drawing,
        &request.paper,
        request.orientation.clone(),
        request.scale_denominator,
        "",
    )
}

pub fn duplicate_drawing(request: &DuplicateDrawingRequest) -> EditResult<ProjectMutationResult> {
    validate_drawing_name(&request.source_drawing)?;
    validate_drawing_name(&request.drawing)?;
    let root = fs::canonicalize(&request.project_path).map_err(|source| EditError::Read {
        path: PathBuf::from(&request.project_path),
        source,
    })?;
    validate_project_for_publish(&root)?;
    let source_dir = root.join("drawings").join(&request.source_drawing);
    let source_layouts =
        fs::read(source_dir.join("layouts.toml")).map_err(|source| EditError::Read {
            path: source_dir.join("layouts.toml"),
            source,
        })?;
    let source_entities =
        fs::read_to_string(source_dir.join("entities.ndjson")).map_err(|source| {
            EditError::Read {
                path: source_dir.join("entities.ndjson"),
                source,
            }
        })?;
    let mut copied = Vec::new();
    let mut replacements = BTreeMap::new();
    for line in source_entities.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut value: Value = serde_json::from_str(line)
            .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
        let entity: Entity = serde_json::from_value(value.clone())
            .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
        let id = next_id();
        replacements.insert(
            entity.id().clone(),
            cad_model::EntityId::parse(&id)
                .map_err(|error| EditError::InvalidEntity(error.to_string()))?,
        );
        value["id"] = Value::String(id);
        copied.push((value, entity));
    }
    let copied = copied
        .into_iter()
        .map(|(mut value, mut entity)| {
            cad_model::remap_dimension_references(&mut entity, &replacements);
            if let Entity::Dimension {
                measurement: Some(measurement),
                ..
            } = entity
            {
                value["measurement"] = serde_json::to_value(measurement)
                    .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
            }
            serde_json::to_string(&value)
                .map_err(|error| EditError::InvalidEntity(error.to_string()))
        })
        .collect::<EditResult<Vec<_>>>()?;
    let entities = if copied.is_empty() {
        String::new()
    } else {
        copied.join("\n") + "\n"
    };
    publish_drawing_bytes(
        &root,
        &request.drawing,
        &source_layouts,
        entities.as_bytes(),
    )
}

fn publish_drawing(
    project_path: &Path,
    drawing: &str,
    paper: &str,
    orientation: cad_model::SheetOrientation,
    scale_denominator: u32,
    entities: &str,
) -> EditResult<ProjectMutationResult> {
    let root = fs::canonicalize(project_path).map_err(|source| EditError::Read {
        path: project_path.to_path_buf(),
        source,
    })?;
    validate_project_for_publish(&root)?;
    let layouts = template_layouts(paper, orientation, scale_denominator);
    let layouts = toml::to_string_pretty(&layouts)
        .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
    publish_drawing_bytes(&root, drawing, layouts.as_bytes(), entities.as_bytes())
}

pub(crate) fn publish_drawing_bytes(
    root: &Path,
    drawing: &str,
    layouts: &[u8],
    entities: &[u8],
) -> EditResult<ProjectMutationResult> {
    let destination = root.join("drawings").join(drawing);
    if destination.exists() {
        return Err(EditError::RevisionConflict);
    }
    let mut project = cad_model::load_project(root)
        .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
    let layouts_text = std::str::from_utf8(layouts)
        .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
    let entities_text = std::str::from_utf8(entities)
        .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
    project.drawings.push(cad_model::DrawingSource {
        name: drawing.to_owned(),
        layouts: toml::from_str(layouts_text)
            .map_err(|error| EditError::InvalidEntity(error.to_string()))?,
        entities: entities_text
            .lines()
            .enumerate()
            .map(|(index, line)| {
                Ok(EntityRecord {
                    line: index + 1,
                    entity: serde_json::from_str(line)
                        .map_err(|error| EditError::InvalidEntity(error.to_string()))?,
                })
            })
            .collect::<EditResult<Vec<_>>>()?,
    });
    validate_loaded_project_for_publish(&project)?;
    let staging_root = root.join("build");
    fs::create_dir_all(&staging_root).map_err(|source| EditError::Write {
        path: staging_root.clone(),
        source,
    })?;
    let staging = tempfile::Builder::new()
        .prefix(".cad-drawing-")
        .tempdir_in(&staging_root)
        .map_err(|source| EditError::Write {
            path: staging_root,
            source,
        })?;
    write_synced(&staging.path().join("layouts.toml"), layouts)?;
    write_synced(&staging.path().join("entities.ndjson"), entities)?;
    publish_directory_no_replace(staging.path(), &destination)?;
    Ok(ProjectMutationResult {
        project_path: root.to_string_lossy().into_owned(),
        drawing: drawing.to_owned(),
        changed_files: vec![
            format!("drawings/{drawing}/layouts.toml"),
            format!("drawings/{drawing}/entities.ndjson"),
        ],
    })
}

fn validate_template(paper: &str, scale_denominator: u32) -> EditResult<()> {
    if !matches!(paper, "A3" | "A4") {
        return Err(EditError::InvalidEntity(
            "template paper must be A3 or A4".to_owned(),
        ));
    }
    if !matches!(scale_denominator, 20 | 50 | 100 | 200) {
        return Err(EditError::InvalidEntity(
            "template scale must be 1:20, 1:50, 1:100, or 1:200".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_source_component(value: &str, label: &str) -> EditResult<()> {
    let mut components = Path::new(value).components();
    if value.trim().is_empty()
        || value != value.trim()
        || value.contains(['/', '\\'])
        || value.chars().any(char::is_control)
        || !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return Err(EditError::InvalidEntity(format!(
            "{label} must be one safe path component"
        )));
    }
    Ok(())
}

fn validate_project_for_publish(root: &Path) -> EditResult<()> {
    let project = cad_model::load_project(root)
        .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
    validate_loaded_project_for_publish(&project)
}

fn validate_loaded_project_for_publish(project: &ProjectSource) -> EditResult<()> {
    let errors = cad_check::check_loaded_project(project)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(EditError::CheckFailed(errors.join("; ")))
    }
}

fn write_drawing_template(
    root: &Path,
    drawing: &str,
    paper: &str,
    orientation: cad_model::SheetOrientation,
    scale_denominator: u32,
    entities: &str,
) -> EditResult<()> {
    let drawing_dir = root.join("drawings").join(drawing);
    write_toml(
        &drawing_dir.join("layouts.toml"),
        &template_layouts(paper, orientation, scale_denominator),
    )?;
    write_synced(&drawing_dir.join("entities.ndjson"), entities.as_bytes())
}

fn template_layouts(
    paper: &str,
    orientation: cad_model::SheetOrientation,
    scale_denominator: u32,
) -> cad_model::LayoutsConfig {
    cad_model::LayoutsConfig {
        schema_version: cad_model::CURRENT_SCHEMA_VERSION.to_owned(),
        active_layout: "default".to_owned(),
        layouts: BTreeMap::from([(
            "default".to_owned(),
            cad_model::LayoutConfig {
                name: "default".to_owned(),
                paper: paper.to_owned(),
                orientation,
                scale: format!("1/{scale_denominator}"),
                origin: [0.0, 0.0],
                margins: [10.0; 4],
                plot_area: None,
                viewports: vec![],
            },
        )]),
    }
}

fn default_layers(scale_denominator: u32) -> cad_model::LayerRules {
    let specs = [
        ("0-1", "WALL", 0.35, true),
        ("0-2", "OPENING", 0.25, true),
        ("0-3", "FIXTURE", 0.18, true),
        ("0-4", "TEXT", 0.18, true),
        ("0-5", "DIMENSION", 0.18, true),
        ("0-6", "HATCH", 0.13, true),
        ("0-7", "AUX", 0.13, false),
    ];
    cad_model::LayerRules {
        groups: BTreeMap::from([(
            "0".to_owned(),
            cad_model::LayerGroupDef {
                name: "ARCHITECTURE".to_owned(),
                order: 0,
                scale_denominator: f64::from(scale_denominator),
                visible: true,
                locked: false,
            },
        )]),
        active_layer: Some("0-1".to_owned()),
        layers: specs
            .into_iter()
            .enumerate()
            .map(|(order, (id, name, width, printable))| {
                (
                    id.to_owned(),
                    cad_model::LayerDef {
                        name: name.to_owned(),
                        group: Some("0".to_owned()),
                        order: order as u16,
                        locked: false,
                        visible: true,
                        printable,
                        color: "black".to_owned(),
                        line_type: "solid".to_owned(),
                        line_width: width,
                    },
                )
            })
            .collect(),
    }
}

fn default_styles(scale_denominator: u32) -> cad_model::StyleRules {
    let scale = f64::from(scale_denominator);
    cad_model::StyleRules {
        colors: BTreeMap::from([
            (
                "black".to_owned(),
                cad_model::ColorDef {
                    rgb: "#111827".to_owned(),
                    print_rgb: Some("#000000".to_owned()),
                    print_width: 0.18,
                },
            ),
            (
                "blue".to_owned(),
                cad_model::ColorDef {
                    rgb: "#2563EB".to_owned(),
                    print_rgb: Some("#000000".to_owned()),
                    print_width: 0.13,
                },
            ),
        ]),
        line_types: BTreeMap::from([
            ("solid".to_owned(), cad_model::LineTypeDef { dash: vec![] }),
            (
                "dashed".to_owned(),
                cad_model::LineTypeDef {
                    dash: vec![4.0, 2.0],
                },
            ),
            (
                "center".to_owned(),
                cad_model::LineTypeDef {
                    dash: vec![8.0, 2.0, 2.0, 2.0],
                },
            ),
        ]),
        pens: BTreeMap::new(),
        text_styles: BTreeMap::from([(
            "standard".to_owned(),
            cad_model::TextStyleDef {
                font_family: "M PLUS 1p".to_owned(),
                height: 2.5 * scale,
                width: 1.25 * scale,
                spacing: 0.0,
                align: cad_model::TextAlign::Left,
            },
        )]),
        dimension_styles: BTreeMap::from([(
            "standard".to_owned(),
            cad_model::DimensionStyleDef {
                text_style: "standard".to_owned(),
                arrow_size: 1.2 * scale,
                extension_gap: 0.4 * scale,
                precision: 0,
                unit: "mm".to_owned(),
            },
        )]),
    }
}

fn write_toml<T: Serialize>(path: &Path, value: &T) -> EditResult<()> {
    let text = toml::to_string_pretty(value)
        .map_err(|error| EditError::InvalidEntity(error.to_string()))?;
    write_synced(path, text.as_bytes())
}

fn write_synced(path: &Path, bytes: &[u8]) -> EditResult<()> {
    fs::write(path, bytes).map_err(|source| EditError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    fs::File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|source| EditError::Write {
            path: path.to_path_buf(),
            source,
        })
}

fn publish_directory_no_replace(staging: &Path, destination: &Path) -> EditResult<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        staging,
        rustix::fs::CWD,
        destination,
        rustix::fs::RenameFlags::NOREPLACE,
    )
    .map_err(|error| {
        if error == rustix::io::Errno::EXIST || error == rustix::io::Errno::NOTEMPTY {
            EditError::RevisionConflict
        } else {
            EditError::Write {
                path: destination.to_path_buf(),
                source: std::io::Error::from_raw_os_error(error.raw_os_error()),
            }
        }
    })
}
