//! SVG renderer crate.
//!
//! This crate turns the typed CAD model into the canonical SVG output. SVG is
//! the only Phase 3 render target, so all view conversion happens here.

use cad_model::{
    BBox, DrawingSource, Entity, EntityRecord, LayerDef, LayoutConfig, Point, ProjectEntityIndex,
    ProjectSource, TextAlign, TextStyleDef, entity_bbox,
};
use std::fmt::Write as _;
use svg::Document;
use svg::Node;
use svg::node::element::path::Data;
use svg::node::element::{
    Circle, ClipPath, Definitions, Ellipse as SvgEllipse, Group, Line, Path, Polyline, Rectangle,
    Text,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("invalid sheet viewport: {0}")]
    InvalidViewport(String),
    #[error("dimension {entity_id}: {message}")]
    InvalidDimension { entity_id: String, message: String },
    #[error("entity {entity_id}: {source}")]
    InvalidHatch {
        entity_id: String,
        source: cad_model::HatchError,
    },
    #[error("project has no drawings")]
    NoDrawings,
    #[error("drawing {name:?} was not found")]
    MissingDrawing { name: String },
    #[error("layout {layout:?} was not found in drawing {drawing:?}")]
    MissingLayout { drawing: String, layout: String },
    #[error("drawing has no active layout")]
    MissingActiveLayout,
    #[error("unsupported paper {paper:?}")]
    UnsupportedPaper { paper: String },
    #[error("unsupported scale {scale:?}")]
    UnsupportedScale { scale: String },
    #[error("entity {entity_id:?} references missing layer {layer:?}")]
    MissingLayer { entity_id: String, layer: String },
    #[error("entity {entity_id:?} references missing color {color:?}")]
    MissingColor { entity_id: String, color: String },
    #[error("entity {entity_id:?} references missing pen {pen:?}")]
    MissingPen { entity_id: String, pen: String },
    #[error("entity {entity_id:?} references missing line type {line_type:?}")]
    MissingLineType {
        entity_id: String,
        line_type: String,
    },
    #[error("text entity {entity_id:?} references missing style {style:?}")]
    MissingTextStyle { entity_id: String, style: String },
    #[error("dimension entity {entity_id:?} references missing style {style:?}")]
    MissingDimensionStyle { entity_id: String, style: String },
    #[error("entity {entity_id:?} does not have a valid bbox")]
    MissingBBox { entity_id: String },
}

pub type RenderResult<T> = Result<T, RenderError>;

pub fn render_project_svg(project: &ProjectSource) -> RenderResult<String> {
    let Some(drawing) = project.drawings.first() else {
        return Err(RenderError::NoDrawings);
    };
    render_drawing_svg(project, &drawing.name)
}

pub fn render_drawing_svg(project: &ProjectSource, drawing_name: &str) -> RenderResult<String> {
    render_drawing_layout_svg(project, drawing_name, None)
}

pub fn render_drawing_layout_svg(
    project: &ProjectSource,
    drawing_name: &str,
    layout_name: Option<&str>,
) -> RenderResult<String> {
    let drawing = project
        .drawings
        .iter()
        .find(|candidate| candidate.name == drawing_name)
        .ok_or_else(|| RenderError::MissingDrawing {
            name: drawing_name.to_owned(),
        })?;
    let layout = match layout_name {
        Some(name) => {
            drawing
                .layouts
                .layouts
                .get(name)
                .ok_or_else(|| RenderError::MissingLayout {
                    drawing: drawing_name.to_owned(),
                    layout: name.to_owned(),
                })?
        }
        None => drawing
            .layouts
            .active()
            .ok_or(RenderError::MissingActiveLayout)?,
    };
    let entity_index = ProjectEntityIndex::new(project);
    let viewport = Viewport::from_drawing_layout(project, &entity_index, drawing, layout)?;

    let mut root = Group::new().set("id", drawing.name.clone());
    root = root.add(
        Rectangle::new()
            .set("data-layout", layout.name.clone())
            .set("data-paper-frame", true)
            .set("x", layout.origin[0])
            .set(
                "y",
                svg_y(layout.origin[1] + viewport.paper_height_mm * viewport.scale),
            )
            .set("width", viewport.paper_width_mm * viewport.scale)
            .set("height", viewport.paper_height_mm * viewport.scale)
            .set("fill", "none")
            .set("stroke", "#888")
            .set("stroke-dasharray", "8 4"),
    );
    if let Some([x1, y1, x2, y2]) = layout.plot_area {
        root = root.add(
            Rectangle::new()
                .set("data-layout", layout.name.clone())
                .set("data-plot-area", true)
                .set("x", x1)
                .set("y", svg_y(y2))
                .set("width", x2 - x1)
                .set("height", y2 - y1)
                .set("fill", "none")
                .set("stroke", "#3b82f6")
                .set("stroke-dasharray", "4 3"),
        );
    }
    if layout.viewports.is_empty() {
        for record in &drawing.entities {
            root = root.add(render_entity(
                project,
                &entity_index,
                record,
                viewport.scale,
            )?);
        }
    } else {
        cad_model::validate_layout_viewports(project, layout)
            .map_err(RenderError::InvalidViewport)?;
        for (index, view) in layout.viewports.iter().enumerate() {
            let source = project
                .drawings
                .iter()
                .find(|d| d.name == view.drawing)
                .expect("validated viewport drawing");
            let scale =
                cad_model::parse_layout_scale(&view.scale).expect("validated viewport scale");
            let factor = viewport.scale / scale;
            let at = [
                layout.origin[0] + view.at_mm[0] * viewport.scale,
                layout.origin[1] + view.at_mm[1] * viewport.scale,
            ];
            let clip_id = format!("cad-sheet-viewport-{index}");
            let rect = Rectangle::new()
                .set("x", at[0])
                .set("y", svg_y(at[1] + view.size_mm[1] * viewport.scale))
                .set("width", view.size_mm[0] * viewport.scale)
                .set("height", view.size_mm[1] * viewport.scale);
            root = root.add(
                Definitions::new().add(
                    ClipPath::new()
                        .set("id", clip_id.clone())
                        .set("clipPathUnits", "userSpaceOnUse")
                        .add(rect),
                ),
            );
            let mut geometry = Group::new().set(
                "transform",
                format!(
                    "translate({} {}) scale({factor})",
                    at[0] - view.origin[0] * factor,
                    svg_y(at[1] - view.origin[1] * factor)
                ),
            );
            for record in &source.entities {
                if !view.layers.is_empty()
                    && !view
                        .layers
                        .iter()
                        .any(|layer| layer == record.entity.layer())
                {
                    continue;
                }
                let mut entity = render_entity(project, &entity_index, record, scale)?;
                sheet_metadata(&mut entity);
                geometry = geometry.add(entity);
            }
            root = root.add(
                Group::new()
                    .set("data-sheet-viewport", view.name.clone())
                    .set("data-source-drawing", view.drawing.clone())
                    .set("data-viewport-scale", view.scale.clone())
                    .set("clip-path", format!("url(#{clip_id})"))
                    .add(geometry),
            );
        }
    }

    let document = Document::new()
        .set("viewBox", viewport.view_box())
        .set("width", "100%")
        .set("height", "100%")
        .set("preserveAspectRatio", "xMinYMin meet")
        .set("data-paper-width-mm", viewport.paper_width_mm)
        .set("data-paper-height-mm", viewport.paper_height_mm)
        .set("data-drawing", drawing.name.clone())
        .add(root);

    Ok(document.to_string())
}

fn sheet_metadata(node: &mut dyn Node) {
    if let Some(attributes) = node.get_attributes_mut() {
        if let Some(id) = attributes.remove("data-entity-id") {
            attributes.insert("data-source-entity-id".into(), id);
            attributes.remove("id");
        }
        if let Some(bbox) = attributes.remove("data-bbox") {
            attributes.insert("data-source-bbox".into(), bbox);
        }
    }
    if let Some(children) = node.get_children_mut() {
        for child in children {
            sheet_metadata(child.as_mut());
        }
    }
}

fn render_entity(
    project: &ProjectSource,
    entity_index: &ProjectEntityIndex<'_>,
    record: &EntityRecord,
    paper_scale: f64,
) -> RenderResult<Group> {
    render_entity_with_depth(project, entity_index, record, 0, paper_scale, 1.0)
}

fn render_entity_with_depth(
    project: &ProjectSource,
    entity_index: &ProjectEntityIndex<'_>,
    record: &EntityRecord,
    depth: usize,
    paper_scale: f64,
    block_scale: f64,
) -> RenderResult<Group> {
    let entity_id = record.entity.id().as_str().to_owned();
    if !block_scale.is_finite() || block_scale <= 0.0 {
        return Err(RenderError::MissingBBox { entity_id });
    }
    let evaluated_dimension = if matches!(
        record.entity,
        Entity::Dimension {
            measurement: Some(_),
            ..
        }
    ) {
        Some(
            cad_model::dimension_primitives_with_index(project, entity_index, &record.entity)
                .map_err(|message| RenderError::InvalidDimension {
                    entity_id: entity_id.clone(),
                    message,
                })?,
        )
    } else {
        None
    };
    let layer = resolve_layer(project, &record.entity)?;
    let layer_group = layer
        .group
        .as_ref()
        .and_then(|group_id| project.layers.groups.get(group_id));
    let visible = layer.visible && layer_group.is_none_or(|group| group.visible);
    let locked = layer.locked || layer_group.is_some_and(|group| group.locked);
    let mut stroke = resolve_stroke(project, &record.entity, layer)?;
    // Entity coordinates are model millimetres; pen widths are paper millimetres.
    // Undo inherited block scale so a component's pen weight stays constant.
    stroke.width *= paper_scale / block_scale;
    for dash in &mut stroke.dash {
        *dash /= block_scale;
    }
    let bbox = if let Some(primitives) = &evaluated_dimension {
        primitives
            .iter()
            .map(|primitive| {
                render_entity_bbox_with_depth(project, Some(entity_index), primitive, depth + 1)
            })
            .collect::<Option<Vec<_>>>()
            .and_then(|boxes| boxes.into_iter().reduce(BBox::union))
    } else {
        render_entity_bbox_with_depth(project, Some(entity_index), &record.entity, depth)
    }
    .ok_or_else(|| RenderError::MissingBBox {
        entity_id: entity_id.clone(),
    })?;

    let mut group = Group::new()
        .set("data-layer", record.entity.layer())
        .set("data-layer-visible", visible)
        .set("data-layer-locked", locked)
        .set(
            "data-bbox",
            format!(
                "{},{},{},{}",
                cad_model::format_decimal_mm(bbox.min[0]),
                cad_model::format_decimal_mm(bbox.min[1]),
                cad_model::format_decimal_mm(bbox.max[0]),
                cad_model::format_decimal_mm(bbox.max[1])
            ),
        );
    group = if depth == 0 {
        group.set("data-entity-id", entity_id)
    } else {
        group.set("data-block-child-id", entity_id)
    };
    if !stroke.dash.is_empty() {
        group = group.set("stroke-dasharray", stroke.dash_attr());
    }
    if !visible {
        group = group.set("style", "display:none");
    }

    match &record.entity {
        Entity::Line { p1, p2, .. } => {
            group = group.add(
                Line::new()
                    .set("x1", p1[0])
                    .set("y1", svg_y(p1[1]))
                    .set("x2", p2[0])
                    .set("y2", svg_y(p2[1]))
                    .set("fill", "none")
                    .set("stroke", stroke.color.clone())
                    .set("data-screen-stroke-width", stroke.screen_width_attr())
                    .set("stroke-width", stroke.width_attr()),
            );
        }
        Entity::Polyline { points, closed, .. } => {
            if *closed {
                group = group.add(path_from_points(points, true, &stroke));
            } else {
                group = group.add(
                    Polyline::new()
                        .set("points", points_attr(points))
                        .set("fill", "none")
                        .set("stroke", stroke.color.clone())
                        .set("data-screen-stroke-width", stroke.screen_width_attr())
                        .set("stroke-width", stroke.width_attr()),
                );
            }
        }
        Entity::Arc {
            center,
            radius,
            start_deg,
            end_deg,
            ..
        } => {
            group = group.add(arc_path(*center, *radius, *start_deg, *end_deg, &stroke));
        }
        Entity::Circle { center, radius, .. } => {
            group = group.add(
                Circle::new()
                    .set("cx", center[0])
                    .set("cy", svg_y(center[1]))
                    .set("r", *radius)
                    .set("fill", "none")
                    .set("stroke", stroke.color.clone())
                    .set("data-screen-stroke-width", stroke.screen_width_attr())
                    .set("stroke-width", stroke.width_attr()),
            );
        }
        Entity::Ellipse {
            center,
            radius_x,
            radius_y,
            rotation_deg,
            start_deg,
            end_deg,
            ..
        } => {
            if (end_deg - start_deg).abs() >= 360.0 - 1e-9 {
                group = group.add(
                    SvgEllipse::new()
                        .set("cx", center[0])
                        .set("cy", svg_y(center[1]))
                        .set("rx", *radius_x)
                        .set("ry", *radius_y)
                        .set(
                            "transform",
                            format!(
                                "rotate({} {} {})",
                                normalize_zero(-rotation_deg),
                                center[0],
                                svg_y(center[1])
                            ),
                        )
                        .set("fill", "none")
                        .set("stroke", stroke.color.clone())
                        .set("data-screen-stroke-width", stroke.screen_width_attr())
                        .set("stroke-width", stroke.width_attr()),
                );
            } else {
                group = group.add(ellipse_arc_path(
                    *center,
                    *radius_x,
                    *radius_y,
                    *rotation_deg,
                    *start_deg,
                    *end_deg,
                    &stroke,
                ));
            }
        }
        Entity::Text {
            style,
            at,
            rotation_deg,
            mirror_y,
            writing_mode,
            value,
            ..
        } => {
            let text_style = project.styles.text_styles.get(style).ok_or_else(|| {
                RenderError::MissingTextStyle {
                    entity_id: record.entity.id().as_str().to_owned(),
                    style: style.clone(),
                }
            })?;
            if *writing_mode == cad_model::TextWritingMode::VerticalUpright {
                let mut glyph_style = text_style.clone();
                glyph_style.align = TextAlign::Left;
                group = group.set("data-writing-mode", "vertical_upright");
                for (position, character) in
                    cad_model::upright_text_glyphs(*at, *rotation_deg, *mirror_y, value, text_style)
                {
                    group = group.add(text_node(
                        &position,
                        *rotation_deg,
                        *mirror_y,
                        &character.to_string(),
                        &glyph_style,
                        &stroke.color,
                    ));
                }
            } else {
                group = group.add(text_node(
                    at,
                    *rotation_deg,
                    *mirror_y,
                    value,
                    text_style,
                    &stroke.color,
                ));
            }
        }
        Entity::Dimension {
            measurement: Some(_),
            ..
        } => {
            let primitives = evaluated_dimension.expect("associated dimension evaluated above");
            for entity in primitives {
                group = group.add(render_entity_with_depth(
                    project,
                    entity_index,
                    &EntityRecord {
                        line: record.line,
                        entity,
                    },
                    depth + 1,
                    paper_scale,
                    block_scale,
                )?);
            }
        }
        Entity::Dimension {
            style,
            p1,
            p2,
            offset,
            text_rotation_deg,
            text_mirror_y,
            value,
            ..
        } => {
            let dimension_style = project.styles.dimension_styles.get(style).ok_or_else(|| {
                RenderError::MissingDimensionStyle {
                    entity_id: record.entity.id().as_str().to_owned(),
                    style: style.clone(),
                }
            })?;
            let text_style = project
                .styles
                .text_styles
                .get(&dimension_style.text_style)
                .ok_or_else(|| RenderError::MissingTextStyle {
                    entity_id: record.entity.id().as_str().to_owned(),
                    style: dimension_style.text_style.clone(),
                })?;
            let (d1, d2) =
                cad_model::dimension_offset_segment(*p1, *p2, *offset).ok_or_else(|| {
                    RenderError::MissingBBox {
                        entity_id: record.entity.id().as_str().to_owned(),
                    }
                })?;
            let measured =
                cad_model::evaluate_dimension_with_index(project, entity_index, &record.entity)
                    .map_err(|message| RenderError::InvalidDimension {
                        entity_id: record.entity.id().as_str().to_owned(),
                        message,
                    })?
                    .measured;
            let label = value.clone().unwrap_or_else(|| {
                format!(
                    "{:.*} {}",
                    usize::from(dimension_style.precision),
                    measured,
                    dimension_style.unit
                )
            });
            let extension_start = |source: Point, target: Point| {
                let dx = target[0] - source[0];
                let dy = target[1] - source[1];
                let length = (dx * dx + dy * dy).sqrt();
                if length <= f64::EPSILON {
                    source
                } else {
                    let gap = dimension_style.extension_gap.min(length);
                    [source[0] + dx / length * gap, source[1] + dy / length * gap]
                }
            };
            let e1 = extension_start(*p1, d1);
            let e2 = extension_start(*p2, d2);
            group = group
                .add(stroked_line(e1, d1, &stroke))
                .add(stroked_line(e2, d2, &stroke))
                .add(
                    Line::new()
                        .set("x1", d1[0])
                        .set("y1", svg_y(d1[1]))
                        .set("x2", d2[0])
                        .set("y2", svg_y(d2[1]))
                        .set("fill", "none")
                        .set("stroke", stroke.color.clone())
                        .set("data-screen-stroke-width", stroke.screen_width_attr())
                        .set("stroke-width", stroke.width_attr()),
                )
                .add(dimension_arrow(
                    d1,
                    d2,
                    dimension_style.arrow_size,
                    &stroke.color,
                ))
                .add(dimension_arrow(
                    d2,
                    d1,
                    dimension_style.arrow_size,
                    &stroke.color,
                ))
                .add(text_node_with_anchor(
                    &[(d1[0] + d2[0]) / 2.0, (d1[1] + d2[1]) / 2.0],
                    *text_rotation_deg,
                    *text_mirror_y,
                    &label,
                    text_style,
                    "middle",
                    &stroke.color,
                ));
        }
        Entity::Point {
            at,
            marker_code,
            rotation_deg,
            scale,
            ..
        } => {
            let size = (2.5 * scale.abs()).max(0.5);
            if marker_code.is_none() {
                group = group.add(
                    Circle::new()
                        .set("cx", at[0])
                        .set("cy", svg_y(at[1]))
                        .set("r", size / 2.0)
                        .set("fill", stroke.color.clone())
                        .set("stroke", "none"),
                );
            } else {
                group = group
                    .add(
                        Line::new()
                            .set("x1", at[0] - size)
                            .set("y1", svg_y(at[1]))
                            .set("x2", at[0] + size)
                            .set("y2", svg_y(at[1]))
                            .set("transform", rotate_attr(*rotation_deg, *at))
                            .set("stroke", stroke.color.clone())
                            .set("data-screen-stroke-width", stroke.screen_width_attr())
                            .set("stroke-width", stroke.width_attr()),
                    )
                    .add(
                        Line::new()
                            .set("x1", at[0])
                            .set("y1", svg_y(at[1] - size))
                            .set("x2", at[0])
                            .set("y2", svg_y(at[1] + size))
                            .set("transform", rotate_attr(*rotation_deg, *at))
                            .set("stroke", stroke.color.clone())
                            .set("data-screen-stroke-width", stroke.screen_width_attr())
                            .set("stroke-width", stroke.width_attr()),
                    );
            }
        }
        Entity::Solid { points, fill, .. } => {
            let fill = resolve_fill(project, &record.entity, fill)?;
            let Some(first) = points.first() else {
                return Err(RenderError::MissingBBox {
                    entity_id: record.entity.id().as_str().to_owned(),
                });
            };
            let mut data = Data::new().move_to((first[0], svg_y(first[1])));
            for point in points.iter().skip(1) {
                data = data.line_to((point[0], svg_y(point[1])));
            }
            group = group.add(
                Path::new()
                    .set("d", data.close())
                    .set("fill", fill)
                    .set("stroke", "none"),
            );
        }
        Entity::CurveSolid {
            center,
            radius,
            flatness,
            rotation_deg,
            start_deg,
            end_deg,
            solid_param,
            fill,
            ..
        } => {
            let fill = resolve_fill(project, &record.entity, fill)?;
            group = group.add(curve_solid_path(
                CurveSolidGeometry {
                    center: *center,
                    radius_x: radius.abs(),
                    radius_y: radius.abs() * flatness.abs(),
                    rotation_deg: *rotation_deg,
                    start_deg: *start_deg,
                    end_deg: *end_deg,
                    solid_param: *solid_param,
                },
                &fill,
            ));
        }
        Entity::BlockRef {
            block,
            at,
            rotation_deg,
            scale,
            mirror_x,
            mirror_y,
            ..
        } => {
            if !project.blocks.contains_key(block) {
                let size = 100.0 * scale;
                group = group
                    .add(
                        Line::new()
                            .set("x1", at[0] - size)
                            .set("y1", svg_y(at[1]))
                            .set("x2", at[0] + size)
                            .set("y2", svg_y(at[1]))
                            .set("transform", rotate_attr(*rotation_deg, *at))
                            .set("stroke", stroke.color.clone())
                            .set("data-screen-stroke-width", stroke.screen_width_attr())
                            .set("stroke-width", stroke.width_attr()),
                    )
                    .add(
                        Line::new()
                            .set("x1", at[0])
                            .set("y1", svg_y(at[1] - size))
                            .set("x2", at[0])
                            .set("y2", svg_y(at[1] + size))
                            .set("transform", rotate_attr(*rotation_deg, *at))
                            .set("stroke", stroke.color.clone())
                            .set("data-screen-stroke-width", stroke.screen_width_attr())
                            .set("stroke-width", stroke.width_attr()),
                    )
                    .add(
                        Text::new("")
                            .set("x", at[0])
                            .set("y", svg_y(at[1] + (size * 1.5)))
                            .set("font-size", 250.0 * scale)
                            .set("text-anchor", "middle")
                            .set("transform", rotate_attr(*rotation_deg, *at))
                            .set("fill", stroke.color)
                            .add(svg::node::Text::new(block.clone())),
                    );
            } else {
                let definition = project.blocks.get(block).expect("block checked");
                let base_point = definition.config.base_point;
                let mut block_group = Group::new()
                    .set("data-block-id", block.clone())
                    .set("data-block-reference-id", record.entity.id().as_str())
                    .set(
                        "transform",
                        format!(
                            "translate({} {}) rotate({}) scale({} {}) translate({} {})",
                            at[0],
                            svg_y(at[1]),
                            normalize_zero(-rotation_deg),
                            if *mirror_x { -*scale } else { *scale },
                            if *mirror_y { -*scale } else { *scale },
                            normalize_zero(-base_point[0]),
                            normalize_zero(base_point[1]),
                        ),
                    );
                if depth < 32 {
                    for child in &definition.entities {
                        block_group = block_group.add(render_entity_with_depth(
                            project,
                            entity_index,
                            child,
                            depth + 1,
                            paper_scale,
                            block_scale * scale.abs(),
                        )?);
                    }
                } else {
                    block_group = block_group.add(block_marker(block, 1.0, &stroke));
                }
                group = group.add(block_group);
            }
        }
        Entity::Hatch {
            loops,
            pattern,
            angle_deg,
            scale,
            fill,
            ..
        } => {
            cad_model::validate_hatch(project, &record.entity).map_err(|source| {
                RenderError::InvalidHatch {
                    entity_id: record.entity.id().as_str().to_owned(),
                    source,
                }
            })?;
            let fill_color = fill
                .as_deref()
                .map(|fill| resolve_fill(project, &record.entity, fill))
                .transpose()?
                .unwrap_or_else(|| "none".to_owned());
            let mut data = Data::new();
            let mut has_loop = false;
            for loop_points in loops {
                let Some(first) = loop_points.first() else {
                    continue;
                };
                has_loop = true;
                data = data.move_to((first[0], svg_y(first[1])));
                for point in loop_points.iter().skip(1) {
                    data = data.line_to((point[0], svg_y(point[1])));
                }
                data = data.close();
            }
            if has_loop {
                let solid = pattern == "solid";
                group = group.add(
                    Path::new()
                        .set("d", data)
                        .set(
                            "fill",
                            if solid {
                                fill_color.clone()
                            } else {
                                "none".to_owned()
                            },
                        )
                        .set("fill-rule", "evenodd")
                        .set("stroke", stroke.color.clone())
                        .set("data-screen-stroke-width", stroke.screen_width_attr())
                        .set("stroke-width", stroke.width_attr()),
                );
                if !solid {
                    let mut families = [*angle_deg, 0.0];
                    let family_count = if pattern == "cross" {
                        families[1] = angle_deg.rem_euclid(360.0) + 90.0;
                        2
                    } else {
                        1
                    };
                    let mut hatch_d = String::new();
                    for &angle in &families[..family_count] {
                        for (start, end) in cad_model::hatch_line_segments(loops, angle, *scale)
                            .map_err(|source| RenderError::InvalidHatch {
                                entity_id: record.entity.id().as_str().to_owned(),
                                source,
                            })?
                        {
                            if !hatch_d.is_empty() {
                                hatch_d.push(' ');
                            }
                            let _ = write!(
                                hatch_d,
                                "M{},{} L{},{}",
                                start[0],
                                svg_y(start[1]),
                                end[0],
                                svg_y(end[1])
                            );
                        }
                    }
                    if !hatch_d.is_empty() {
                        group = group.add(
                            Path::new()
                                .set("d", hatch_d)
                                .set("fill", "none")
                                .set("stroke", fill_color)
                                .set("data-screen-stroke-width", stroke.screen_width_attr())
                                .set("stroke-width", stroke.width_attr()),
                        );
                    }
                }
            }
        }
    }

    Ok(group)
}

fn stroked_line(start: Point, end: Point, stroke: &Stroke) -> Line {
    Line::new()
        .set("x1", start[0])
        .set("y1", svg_y(start[1]))
        .set("x2", end[0])
        .set("y2", svg_y(end[1]))
        .set("fill", "none")
        .set("stroke", stroke.color.clone())
        .set("data-screen-stroke-width", stroke.screen_width_attr())
        .set("stroke-width", stroke.width_attr())
}

fn block_marker(block: &str, scale: f64, stroke: &Stroke) -> Group {
    let size = 100.0 * scale;
    Group::new()
        .add(
            Line::new()
                .set("x1", -size)
                .set("y1", 0.0)
                .set("x2", size)
                .set("y2", 0.0)
                .set("stroke", stroke.color.clone())
                .set("data-screen-stroke-width", stroke.screen_width_attr())
                .set("stroke-width", stroke.width_attr()),
        )
        .add(
            Line::new()
                .set("x1", 0.0)
                .set("y1", -size)
                .set("x2", 0.0)
                .set("y2", size)
                .set("stroke", stroke.color.clone())
                .set("data-screen-stroke-width", stroke.screen_width_attr())
                .set("stroke-width", stroke.width_attr()),
        )
        .add(
            Text::new("")
                .set("x", 0.0)
                .set("y", size * 1.5)
                .set("font-size", 250.0 * scale)
                .set("text-anchor", "middle")
                .set("fill", stroke.color.clone())
                .add(svg::node::Text::new(block.to_owned())),
        )
}

fn dimension_arrow(tip: Point, toward: Point, size: f64, color: &str) -> Path {
    let dx = toward[0] - tip[0];
    let dy = toward[1] - tip[1];
    let length = (dx * dx + dy * dy).sqrt();
    if length <= f64::EPSILON || !size.is_finite() || size <= 0.0 {
        return Path::new();
    }
    let ux = dx / length;
    let uy = dy / length;
    let base = [tip[0] + ux * size, tip[1] + uy * size];
    let half = size * 0.35;
    let left = [base[0] - uy * half, base[1] + ux * half];
    let right = [base[0] + uy * half, base[1] - ux * half];
    Path::new()
        .set(
            "d",
            Data::new()
                .move_to((tip[0], svg_y(tip[1])))
                .line_to((left[0], svg_y(left[1])))
                .line_to((right[0], svg_y(right[1])))
                .close(),
        )
        .set("fill", color)
        .set("stroke", "none")
}

fn resolve_layer<'a>(project: &'a ProjectSource, entity: &Entity) -> RenderResult<&'a LayerDef> {
    project
        .layers
        .layers
        .get(entity.layer())
        .ok_or_else(|| RenderError::MissingLayer {
            entity_id: entity.id().as_str().to_owned(),
            layer: entity.layer().to_owned(),
        })
}

fn resolve_stroke(
    project: &ProjectSource,
    entity: &Entity,
    _layer: &LayerDef,
) -> RenderResult<Stroke> {
    let resolved = cad_model::resolve_entity_stroke(project, entity).map_err(style_error)?;
    Ok(Stroke {
        color: resolved.color_rgb,
        width: resolved.line_width_mm,
        screen_width_px: resolved.line_width_mm * 96.0 / 25.4,
        dash: resolved.dash,
    })
}

fn resolve_fill(project: &ProjectSource, entity: &Entity, fill: &str) -> RenderResult<String> {
    cad_model::resolve_fill_color(project, entity, fill).map_err(style_error)
}

fn style_error(error: cad_model::StyleResolutionError) -> RenderError {
    match error {
        cad_model::StyleResolutionError::MissingLayer { entity_id, layer } => {
            RenderError::MissingLayer { entity_id, layer }
        }
        cad_model::StyleResolutionError::MissingPen { entity_id, pen } => {
            RenderError::MissingPen { entity_id, pen }
        }
        cad_model::StyleResolutionError::MissingColor { entity_id, color } => {
            RenderError::MissingColor { entity_id, color }
        }
        cad_model::StyleResolutionError::MissingLineType {
            entity_id,
            line_type,
        } => RenderError::MissingLineType {
            entity_id,
            line_type,
        },
    }
}

fn text_node(
    at: &Point,
    rotation_deg: f64,
    mirror_y: bool,
    value: &str,
    style: &TextStyleDef,
    color: &str,
) -> Text {
    text_node_with_anchor(
        at,
        rotation_deg,
        mirror_y,
        value,
        style,
        text_anchor(&style.align),
        color,
    )
}

fn text_node_with_anchor(
    at: &Point,
    rotation_deg: f64,
    mirror_y: bool,
    value: &str,
    style: &TextStyleDef,
    anchor: &str,
    color: &str,
) -> Text {
    Text::new("")
        .set("x", at[0])
        .set("y", svg_y(at[1]))
        .set("font-family", style.font_family.clone())
        .set("font-size", style.height)
        .set("textLength", cad_model::text_cell_length(value, style))
        .set("lengthAdjust", "spacingAndGlyphs")
        .set("text-anchor", anchor)
        .set(
            "transform",
            text_transform_attr(rotation_deg, mirror_y, *at),
        )
        .set("fill", color)
        .add(svg::node::Text::new(value.to_owned()))
}

fn path_from_points(points: &[Point], close: bool, stroke: &Stroke) -> Path {
    let Some(first) = points.first() else {
        return Path::new();
    };
    let mut data = Data::new().move_to((first[0], svg_y(first[1])));
    for point in points.iter().skip(1) {
        data = data.line_to((point[0], svg_y(point[1])));
    }
    if close {
        data = data.close();
    }
    Path::new()
        .set("d", data)
        .set("fill", "none")
        .set("stroke", stroke.color.clone())
        .set("data-screen-stroke-width", stroke.screen_width_attr())
        .set("stroke-width", stroke.width_attr())
}

fn arc_path(center: Point, radius: f64, start_deg: f64, end_deg: f64, stroke: &Stroke) -> Path {
    let start = polar_point(center, radius, start_deg);
    let end = polar_point(center, radius, end_deg);
    let delta = (end_deg - start_deg).abs();
    let large_arc = if delta > 180.0 { 1 } else { 0 };
    let sweep = if end_deg >= start_deg { 0 } else { 1 };
    let mut data = Data::new().move_to((start[0], svg_y(start[1])));
    if delta >= 360.0 - 1e-9 {
        let midpoint = polar_point(
            center,
            radius,
            start_deg + if end_deg >= start_deg { 180.0 } else { -180.0 },
        );
        data = data
            .elliptical_arc_to((radius, radius, 0, 1, sweep, midpoint[0], svg_y(midpoint[1])))
            .elliptical_arc_to((radius, radius, 0, 1, sweep, start[0], svg_y(start[1])));
    } else {
        data = data.elliptical_arc_to((radius, radius, 0, large_arc, sweep, end[0], svg_y(end[1])));
    }
    Path::new()
        .set("d", data)
        .set("fill", "none")
        .set("stroke", stroke.color.clone())
        .set("data-screen-stroke-width", stroke.screen_width_attr())
        .set("stroke-width", stroke.width_attr())
}

fn ellipse_arc_path(
    center: Point,
    radius_x: f64,
    radius_y: f64,
    rotation_deg: f64,
    start_deg: f64,
    end_deg: f64,
    stroke: &Stroke,
) -> Path {
    let start = cad_model::ellipse_point(center, radius_x, radius_y, rotation_deg, start_deg);
    let end = cad_model::ellipse_point(center, radius_x, radius_y, rotation_deg, end_deg);
    let delta = (end_deg - start_deg).abs();
    let large_arc = if delta > 180.0 { 1 } else { 0 };
    let sweep = if end_deg >= start_deg { 0 } else { 1 };
    let data = Data::new()
        .move_to((start[0], svg_y(start[1])))
        .elliptical_arc_to((
            radius_x,
            radius_y,
            normalize_zero(-rotation_deg),
            large_arc,
            sweep,
            end[0],
            svg_y(end[1]),
        ));
    Path::new()
        .set("d", data)
        .set("fill", "none")
        .set("stroke", stroke.color.clone())
        .set("data-screen-stroke-width", stroke.screen_width_attr())
        .set("stroke-width", stroke.width_attr())
}

struct CurveSolidGeometry {
    center: Point,
    radius_x: f64,
    radius_y: f64,
    rotation_deg: f64,
    start_deg: f64,
    end_deg: f64,
    solid_param: f64,
}

fn curve_solid_path(geometry: CurveSolidGeometry, fill: &str) -> Path {
    let CurveSolidGeometry {
        center,
        radius_x,
        radius_y,
        rotation_deg,
        start_deg,
        end_deg,
        solid_param,
    } = geometry;
    let full = (end_deg - start_deg).abs() >= 360.0 - 1e-9;
    let start = cad_model::ellipse_point(center, radius_x, radius_y, rotation_deg, start_deg);
    let end = cad_model::ellipse_point(center, radius_x, radius_y, rotation_deg, end_deg);
    let delta = (end_deg - start_deg).abs();
    let large_arc = i32::from(delta > 180.0);
    let sweep = i32::from(end_deg < start_deg);
    let mut data = Data::new().move_to((start[0], svg_y(start[1])));
    if full {
        let midpoint =
            cad_model::ellipse_point(center, radius_x, radius_y, rotation_deg, start_deg + 180.0);
        data = data
            .elliptical_arc_to((
                radius_x,
                radius_y,
                normalize_zero(-rotation_deg),
                1,
                sweep,
                midpoint[0],
                svg_y(midpoint[1]),
            ))
            .elliptical_arc_to((
                radius_x,
                radius_y,
                normalize_zero(-rotation_deg),
                1,
                sweep,
                start[0],
                svg_y(start[1]),
            ));
    } else {
        data = data.elliptical_arc_to((
            radius_x,
            radius_y,
            normalize_zero(-rotation_deg),
            large_arc,
            sweep,
            end[0],
            svg_y(end[1]),
        ));
    }
    if solid_param > 0.0 && solid_param < radius_x {
        let ratio = solid_param / radius_x;
        let inner_x = solid_param;
        let inner_y = radius_y * ratio;
        let inner_end = cad_model::ellipse_point(center, inner_x, inner_y, rotation_deg, end_deg);
        let inner_start =
            cad_model::ellipse_point(center, inner_x, inner_y, rotation_deg, start_deg);
        data = data.line_to((inner_end[0], svg_y(inner_end[1])));
        if full {
            let inner_midpoint =
                cad_model::ellipse_point(center, inner_x, inner_y, rotation_deg, start_deg + 180.0);
            data = data
                .elliptical_arc_to((
                    inner_x,
                    inner_y,
                    normalize_zero(-rotation_deg),
                    1,
                    1 - sweep,
                    inner_midpoint[0],
                    svg_y(inner_midpoint[1]),
                ))
                .elliptical_arc_to((
                    inner_x,
                    inner_y,
                    normalize_zero(-rotation_deg),
                    1,
                    1 - sweep,
                    inner_start[0],
                    svg_y(inner_start[1]),
                ));
        } else {
            data = data.elliptical_arc_to((
                inner_x,
                inner_y,
                normalize_zero(-rotation_deg),
                large_arc,
                1 - sweep,
                inner_start[0],
                svg_y(inner_start[1]),
            ));
        }
        data = data.close();
    } else if full {
        data = data.close();
    } else {
        data = data.line_to((center[0], svg_y(center[1]))).close();
    }
    Path::new()
        .set("d", data)
        .set("fill", fill)
        .set("fill-rule", "evenodd")
        .set("stroke", "none")
}

fn points_attr(points: &[Point]) -> String {
    let mut out = String::with_capacity(points.len() * 16);
    for (idx, point) in points.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{},{}", point[0], svg_y(point[1]));
    }
    out
}

fn polar_point(center: Point, radius: f64, deg: f64) -> Point {
    let rad = deg.to_radians();
    [
        normalize_zero(center[0] + (radius * rad.cos())),
        normalize_zero(center[1] + (radius * rad.sin())),
    ]
}

fn svg_y(y: f64) -> f64 {
    normalize_zero(-y)
}

fn normalize_zero(value: f64) -> f64 {
    if value.abs() < 0.000_000_001 {
        0.0
    } else {
        value
    }
}

fn rotate_attr(rotation_deg: f64, at: Point) -> String {
    format!(
        "rotate({} {} {})",
        normalize_zero(-rotation_deg),
        at[0],
        svg_y(at[1])
    )
}

fn text_transform_attr(rotation_deg: f64, mirror_y: bool, at: Point) -> String {
    if !mirror_y {
        return rotate_attr(rotation_deg, at);
    }
    let screen_rotation = (-rotation_deg).to_radians();
    let a = normalize_zero(screen_rotation.cos());
    let b = normalize_zero(screen_rotation.sin());
    let c = b;
    let d = normalize_zero(-screen_rotation.cos());
    let anchor = [at[0], svg_y(at[1])];
    let e = normalize_zero(anchor[0] - (a * anchor[0] + c * anchor[1]));
    let f = normalize_zero(anchor[1] - (b * anchor[0] + d * anchor[1]));
    format!("matrix({a} {b} {c} {d} {e} {f})")
}

fn text_anchor(align: &TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "start",
        TextAlign::Center => "middle",
        TextAlign::Right => "end",
    }
}

#[derive(Debug, Clone)]
struct Stroke {
    color: String,
    width: f64,
    screen_width_px: f64,
    dash: Vec<f64>,
}

impl Stroke {
    fn screen_width_attr(&self) -> String {
        format!("{:.6}", self.screen_width_px)
    }

    fn width_attr(&self) -> String {
        cad_model::format_decimal_mm(self.width)
    }

    fn dash_attr(&self) -> String {
        self.dash
            .iter()
            .map(|value| cad_model::format_decimal_mm(*value))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, Copy)]
struct Viewport {
    paper_width_mm: f64,
    paper_height_mm: f64,
    view_box: (f64, f64, f64, f64),
    scale: f64,
}

impl Viewport {
    fn from_drawing_layout(
        project: &ProjectSource,
        entity_index: &ProjectEntityIndex<'_>,
        drawing: &DrawingSource,
        layout: &LayoutConfig,
    ) -> RenderResult<Self> {
        let (paper_width_mm, paper_height_mm) = cad_model::layout_paper_size_mm(layout)
            .ok_or_else(|| RenderError::UnsupportedPaper {
                paper: layout.paper.clone(),
            })?;
        let scale = cad_model::parse_layout_scale(&layout.scale).ok_or_else(|| {
            RenderError::UnsupportedScale {
                scale: layout.scale.clone(),
            }
        })?;
        let fallback = BBox {
            min: layout.origin,
            max: [
                layout.origin[0] + (paper_width_mm * scale),
                layout.origin[1] + (paper_height_mm * scale),
            ],
        };
        let content_bbox = if layout.viewports.is_empty() {
            drawing_content_bbox(project, entity_index, drawing)?
        } else {
            None
        };
        let content_bbox = content_bbox.map_or(fallback, |bbox| fallback.union(bbox));
        let view_box = cad_model::bbox_svg_view_box(content_bbox);
        Ok(Self {
            paper_width_mm,
            paper_height_mm,
            view_box,
            scale,
        })
    }

    fn view_box(&self) -> (f64, f64, f64, f64) {
        self.view_box
    }
}

fn drawing_content_bbox(
    project: &ProjectSource,
    entity_index: &ProjectEntityIndex<'_>,
    drawing: &DrawingSource,
) -> RenderResult<Option<BBox>> {
    drawing
        .entities
        .iter()
        .map(|record| {
            render_entity_bbox_with_index(project, entity_index, &record.entity).ok_or_else(|| {
                RenderError::MissingBBox {
                    entity_id: record.entity.id().as_str().to_owned(),
                }
            })
        })
        .try_fold(None, |acc, bbox| {
            let bbox = bbox?;
            Ok(Some(acc.map_or(bbox, |current: BBox| current.union(bbox))))
        })
}

/// Bounds of evaluated geometry, including reference dimensions and block placements.
pub fn render_entity_bbox(project: &ProjectSource, entity: &Entity) -> Option<BBox> {
    render_entity_bbox_with_depth(project, None, entity, 0)
}

pub fn render_entity_bbox_with_index(
    project: &ProjectSource,
    entity_index: &ProjectEntityIndex<'_>,
    entity: &Entity,
) -> Option<BBox> {
    render_entity_bbox_with_depth(project, Some(entity_index), entity, 0)
}

fn render_entity_bbox_with_depth(
    project: &ProjectSource,
    entity_index: Option<&ProjectEntityIndex<'_>>,
    entity: &Entity,
    depth: usize,
) -> Option<BBox> {
    match entity {
        Entity::Text {
            style,
            at,
            rotation_deg,
            mirror_y,
            writing_mode,
            value,
            ..
        } => {
            let text_style = project.styles.text_styles.get(style)?;
            if *writing_mode == cad_model::TextWritingMode::VerticalUpright {
                return cad_model::upright_text_bbox(
                    *at,
                    *rotation_deg,
                    *mirror_y,
                    value,
                    text_style,
                );
            }
            text_bbox(
                at,
                *rotation_deg,
                *mirror_y,
                value,
                text_style,
                text_anchor(&text_style.align),
            )
        }
        Entity::Dimension {
            measurement: Some(_),
            ..
        } => {
            let primitives = match entity_index {
                Some(index) => cad_model::dimension_primitives_with_index(project, index, entity),
                None => cad_model::dimension_primitives(project, entity),
            }
            .ok()?;
            primitives
                .iter()
                .map(|primitive| {
                    render_entity_bbox_with_depth(project, entity_index, primitive, depth + 1)
                })
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .reduce(BBox::union)
        }
        Entity::Dimension {
            style,
            p1,
            p2,
            offset,
            text_rotation_deg,
            text_mirror_y,
            value,
            ..
        } => {
            let dimension_style = project.styles.dimension_styles.get(style)?;
            let text_style = project
                .styles
                .text_styles
                .get(&dimension_style.text_style)?;
            let (d1, d2) = cad_model::dimension_offset_segment(*p1, *p2, *offset)?;
            let label = value.clone().unwrap_or_else(|| {
                cad_model::format_decimal_mm(
                    ((p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2)).sqrt(),
                )
            });
            let line_bbox = BBox::from_points(&[*p1, *p2, d1, d2])?;
            let text_bbox = text_bbox(
                &[(d1[0] + d2[0]) / 2.0, (d1[1] + d2[1]) / 2.0],
                *text_rotation_deg,
                *text_mirror_y,
                &label,
                text_style,
                "middle",
            )?;
            Some(line_bbox.union(text_bbox))
        }
        Entity::BlockRef {
            block,
            at,
            rotation_deg,
            scale,
            mirror_x,
            mirror_y,
            ..
        } => {
            if depth >= 32 {
                return entity_bbox(entity);
            }
            let Some(definition) = project.blocks.get(block) else {
                return entity_bbox(entity);
            };
            let mut bounds: Option<BBox> = None;
            for child in &definition.entities {
                let child_bbox =
                    render_entity_bbox_with_depth(project, entity_index, &child.entity, depth + 1)?;
                let corners = [
                    [child_bbox.min[0], child_bbox.min[1]],
                    [child_bbox.min[0], child_bbox.max[1]],
                    [child_bbox.max[0], child_bbox.min[1]],
                    [child_bbox.max[0], child_bbox.max[1]],
                ];
                let transformed = corners.map(|point| {
                    let local = [
                        point[0] - definition.config.base_point[0],
                        point[1] - definition.config.base_point[1],
                    ];
                    cad_model::rotate_point_deg(
                        [
                            at[0] + local[0] * scale * if *mirror_x { -1.0 } else { 1.0 },
                            at[1] + local[1] * scale * if *mirror_y { -1.0 } else { 1.0 },
                        ],
                        *at,
                        *rotation_deg,
                    )
                });
                if let Some(child_bbox) = BBox::from_points(&transformed) {
                    bounds = Some(bounds.map_or(child_bbox, |current| current.union(child_bbox)));
                }
            }
            bounds.or_else(|| entity_bbox(entity))
        }
        _ => entity_bbox(entity),
    }
}

fn text_bbox(
    at: &Point,
    rotation_deg: f64,
    mirror_y: bool,
    value: &str,
    style: &TextStyleDef,
    anchor: &str,
) -> Option<BBox> {
    let width = cad_model::text_cell_length(value, style);
    let height = style.height.max(0.0);
    if !at[0].is_finite()
        || !at[1].is_finite()
        || !rotation_deg.is_finite()
        || !width.is_finite()
        || !height.is_finite()
    {
        return None;
    }
    let x0 = match anchor {
        "middle" => at[0] - (width / 2.0),
        "end" => at[0] - width,
        _ => at[0],
    };
    let (y0, y1) = if mirror_y {
        (at[1] - height, at[1])
    } else {
        (at[1], at[1] + height)
    };
    let corners = [[x0, y0], [x0 + width, y0], [x0, y1], [x0 + width, y1]];
    let rotated = corners.map(|point| cad_model::rotate_point_deg(point, *at, rotation_deg));
    BBox::from_points(&rotated)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upright_annotations_render_per_glyph_and_bound_the_actual_columns() {
        let temp = fixture_project();
        let mut project = cad_model::load_project(temp.path()).unwrap();
        let entity = Entity::Text {
            schema_version: "0.3".into(),
            id: cad_model::EntityId::parse("ent_01JZ0000000000000000000002").unwrap(),
            layer: "0-1".into(),
            pen: None,
            style: "note".into(),
            at: [1000., 2000.],
            rotation_deg: 0.,
            mirror_y: false,
            writing_mode: cad_model::TextWritingMode::VerticalUpright,
            value: "室名\nA2".into(),
        };
        assert_eq!(
            render_entity_bbox(&project, &entity),
            Some(BBox {
                min: [875., 1500.],
                max: [1125., 2000.]
            })
        );
        project.drawings[0].entities = vec![EntityRecord { line: 1, entity }];
        let svg = render_project_svg(&project).unwrap();
        assert!(svg.contains("data-writing-mode=\"vertical_upright\""));
        assert_eq!(svg.matches("<text ").count(), 4);
        assert!(svg.contains("x=\"1000\" y=\"-1750\""), "{svg}");
        assert!(svg.contains("x=\"875\" y=\"-1500\""), "{svg}");
    }
    #[test]
    fn sheet_viewports_have_independent_scales_clips_and_noninteractive_source_metadata() {
        let mut project = cad_model::load_project(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/house-small"),
        )
        .unwrap();
        if let Entity::Line { p1, p2, .. } = &mut project.drawings[0].entities[0].entity {
            *p1 = [1000., 2000.];
            *p2 = [2000., 2000.];
        } else {
            panic!()
        }
        let views = vec![
            cad_model::LayoutViewport {
                name: "Plan".into(),
                drawing: "plan_1f".into(),
                origin: [1000., 2000.],
                at_mm: [10., 10.],
                size_mm: [100., 100.],
                scale: "1/100".into(),
                layers: vec![],
            },
            cad_model::LayoutViewport {
                name: "Detail".into(),
                drawing: "plan_1f".into(),
                origin: [1000., 2000.],
                at_mm: [150., 10.],
                size_mm: [100., 100.],
                scale: "1/20".into(),
                layers: vec![],
            },
        ];
        project.drawings[0]
            .layouts
            .layouts
            .get_mut("default")
            .unwrap()
            .viewports = views;
        let svg = render_drawing_svg(&project, "plan_1f").unwrap();
        assert!(svg.contains("translate(0 1000) scale(1)"));
        assert!(svg.contains("translate(10000 9000) scale(5)"));
        assert_eq!(svg.matches("data-source-entity-id=").count(), 2);
        assert!(!svg.contains("data-entity-id="));
        assert!(!svg.contains("data-bbox="));
        assert!(svg.contains("clip-path=\"url(#cad-sheet-viewport-1)\""));
        assert!(svg.contains("stroke-width=\"25\""));
        assert!(svg.contains("stroke-width=\"5\""));
        project.drawings[0]
            .layouts
            .layouts
            .get_mut("default")
            .unwrap()
            .viewports[0]
            .at_mm = [400., 0.];
        assert!(render_drawing_svg(&project, "plan_1f").is_err());
    }

    #[test]
    fn paper_pen_width_is_scaled_to_model_units_but_not_component_size() {
        let project = cad_model::load_project(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad-acceptance"),
        )
        .unwrap();
        let svg = render_project_svg(&project).unwrap();
        assert!(svg.contains("stroke-width=\"12.5\""));
        assert!(svg.contains("data-screen-stroke-width=\"0.944882\""));
        assert!(!svg.contains("stroke-width=\"0.25mm\""));
        let mut reference = project.drawings[0]
            .entities
            .iter()
            .find(|record| matches!(record.entity, Entity::BlockRef { .. }))
            .unwrap()
            .clone();
        if let Entity::BlockRef { scale, .. } = &mut reference.entity {
            *scale = 2.0;
        }
        let block_svg = render_entity(
            &project,
            &ProjectEntityIndex::new(&project),
            &reference,
            50.0,
        )
        .unwrap()
        .to_string();
        assert!(block_svg.contains("scale(2 2)"));
        assert!(block_svg.contains("stroke-width=\"6.25\""));
        assert!(block_svg.contains("data-screen-stroke-width=\"0.944882\""));
        assert!(
            svg.lines()
                .filter(|line| line.contains("stroke-width=\""))
                .all(|line| line.contains("data-screen-stroke-width"))
        );
    }

    #[test]
    fn plot_area_is_already_in_model_coordinates() {
        let mut project = cad_model::load_project(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad-acceptance"),
        )
        .unwrap();
        project.drawings[0]
            .layouts
            .layouts
            .get_mut("default")
            .unwrap()
            .plot_area = Some([1000.0, 2000.0, 1500.0, 2500.0]);
        let svg = render_project_svg(&project).unwrap();
        let plot = svg
            .lines()
            .find(|line| line.contains("data-plot-area=\"true\""))
            .unwrap();
        for expected in [
            "width=\"500\"",
            "height=\"500\"",
            "x=\"1000\"",
            "y=\"-2500\"",
        ] {
            assert!(plot.contains(expected));
        }
    }

    #[test]
    fn acceptance_drawing_contains_evaluated_dimensions_and_reflections() {
        let project = cad_model::load_project(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad-acceptance"),
        )
        .unwrap();
        let svg = render_project_svg(&project).unwrap();
        for label in [
            "5000 mm",
            "4000 mm",
            "1500 mm",
            "60 °",
            "φ1200 mm",
            "R500 mm",
        ] {
            assert!(svg.contains(label), "{label}");
        }
        assert!(svg.contains("scale(-1 1)"));
        assert!(svg.contains("scale(-1 -1)"));
    }

    #[test]
    fn associative_dimension_renders_current_measurement() {
        let mut project = cad_model::load_project(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/house-small"),
        )
        .unwrap();
        let source = project.drawings[0].entities[0].entity.id().clone();
        let anchor = |feature| cad_model::DimensionAnchor::Entity {
            entity_id: source.clone(),
            feature,
            index: None,
        };
        project.drawings[0].entities.push(EntityRecord {
            line: 2,
            entity: Entity::Dimension {
                schema_version: cad_model::CURRENT_SCHEMA_VERSION.to_owned(),
                id: cad_model::EntityId::parse("ent_01JZ0000000000000000000099").unwrap(),
                layer: "0-1".to_owned(),
                pen: None,
                style: "dim_100".to_owned(),
                measurement: Some(Box::new(cad_model::DimensionMeasurement::Horizontal {
                    first: anchor(cad_model::DimensionFeature::Start),
                    second: anchor(cad_model::DimensionFeature::End),
                })),
                p1: [0.0, 0.0],
                p2: [1.0, 0.0],
                offset: 100.0,
                text_rotation_deg: 0.0,
                text_mirror_y: false,
                value: None,
            },
        });
        assert!(render_project_svg(&project).unwrap().contains("910 mm"));
        if let Entity::Line { p2, .. } = &mut project.drawings[0].entities[0].entity {
            p2[0] += 300.0;
        }
        assert!(render_project_svg(&project).unwrap().contains("1210 mm"));
        project.drawings[0].entities.remove(0);
        assert!(render_project_svg(&project).is_err());
    }

    #[test]
    fn invalid_hatches_fail_before_output_is_returned() {
        let root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/house-small");
        {
            let (pattern, fill, width) = ("unknown", Some("jw_black"), 10.0);
            let mut project = cad_model::load_project(&root).unwrap();
            let entity = Entity::Hatch {
                schema_version: "0.3".to_owned(),
                id: cad_model::EntityId::parse("ent_01JZ0000000000000000000010").unwrap(),
                layer: "0-1".to_owned(),
                pen: None,
                loops: vec![vec![[0.0, 0.0], [width, 0.0], [width, 10.0], [0.0, 10.0]]],
                pattern: pattern.to_owned(),
                angle_deg: 0.0,
                scale: 1.0,
                fill: fill.map(str::to_owned),
            };
            project.drawings[0]
                .entities
                .push(cad_model::EntityRecord { line: 2, entity });
            assert!(matches!(
                render_drawing_svg(&project, "plan_1f"),
                Err(RenderError::InvalidHatch { .. })
            ));
        }
    }
    use std::fs::{create_dir_all, write};

    #[test]
    fn group_visibility_and_lock_are_applied_without_changing_layer_flags() {
        let root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/house-small");
        let mut project = cad_model::load_project(root).expect("example should load");
        project.layers.groups.insert(
            "group-a".to_owned(),
            cad_model::LayerGroupDef {
                name: "Group A".to_owned(),
                order: 0,
                scale_denominator: 100.0,
                visible: false,
                locked: true,
            },
        );
        {
            let layer = project.layers.layers.get_mut("0-1").expect("fixture layer");
            layer.group = Some("group-a".to_owned());
            layer.visible = true;
            layer.locked = false;
        }

        let svg = render_project_svg(&project).expect("svg should render");

        assert!(svg.contains("data-layer-locked=\"true\""));
        assert!(svg.contains("data-layer-visible=\"false\""));
        assert!(svg.contains("style=\"display:none\""));
        let layer = project.layers.layers.get("0-1").expect("fixture layer");
        assert!(layer.visible);
        assert!(!layer.locked);
    }

    #[test]
    fn renders_representative_geometry_and_selection_metadata() {
        let temp = fixture_project();
        let project = cad_model::load_project(temp.path()).expect("fixture should load");

        let svg = render_project_svg(&project).expect("svg should render");

        for (suffix, bbox, kind, label) in [
            ("0", "0,0,910,0", "<line", "x2=\"910\""),
            ("1", "0,0,500,500", "<path", "M500,0 A500,500,0,0,0,0,-500"),
            ("2", "100,200,600,450", "<text", "note"),
            ("3", "0,0,910,370", "<line", "910 mm"),
            ("4", "452.5,-2.5,457.5,2.5", "<text", "door_910"),
        ] {
            let id = format!("data-entity-id=\"ent_01JZ000000000000000000000{suffix}\"");
            let start = svg.find(&id).unwrap();
            let start = svg[..start].rfind("<g ").unwrap();
            let group = &svg[start..start + svg[start..].find("</g>").unwrap()];
            let actual_bbox = group
                .split("data-bbox=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let actual = actual_bbox
                .split(',')
                .map(|v| v.parse::<f64>().unwrap())
                .collect::<Vec<_>>();
            let expected = bbox
                .split(',')
                .map(|v| v.parse::<f64>().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(actual.len(), expected.len());
            for (a, b) in actual.iter().zip(&expected) {
                assert!((a - b).abs() < 1e-9, "{actual_bbox} != {bbox}");
            }
            assert!(group.contains("data-layer=\"0-1\""));
            assert!(group.contains(kind) && group.contains(label));
        }
        assert!(svg.contains("data-paper-width-mm=\"420\""));
        assert!(svg.contains("data-paper-height-mm=\"297\""));
        assert!(svg.contains("font-size=\"250\""));
        assert!(!svg.contains("matrix("));
    }

    #[test]
    fn renders_full_and_partial_ellipses() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"ellipse","layer":"0-1","center":[10.0,20.0],"radius_x":4.0,"radius_y":2.0,"rotation_deg":30.0,"start_deg":0.0,"end_deg":360.0}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"ellipse","layer":"0-1","center":[0.0,0.0],"radius_x":8.0,"radius_y":3.0,"rotation_deg":45.0,"start_deg":0.0,"end_deg":180.0}"#,
            ]
            .join("\n"),
        )
        .expect("ellipse entities should be writable");
        let project = cad_model::load_project(temp.path()).expect("fixture should load");

        let svg = render_project_svg(&project).expect("ellipses should render");

        assert!(svg.contains("<ellipse"));
        assert!(svg.contains("transform=\"rotate(-30 10 -20)\""));
        assert!(svg.contains("A8,3,-45,0,0"));
        assert!(svg.contains("data-bbox="));
    }

    #[test]
    fn full_curve_solid_ring_uses_two_arcs_for_each_boundary() {
        let path = curve_solid_path(
            CurveSolidGeometry {
                center: [0.0, 0.0],
                radius_x: 10.0,
                radius_y: 5.0,
                rotation_deg: 0.0,
                start_deg: 0.0,
                end_deg: 360.0,
                solid_param: 4.0,
            },
            "#000000",
        )
        .to_string();

        assert_eq!(path.matches('A').count(), 4);
        assert!(path.contains("fill-rule=\"evenodd\""));
    }

    #[test]
    fn renders_mirrored_text_and_rotated_dimension_geometry() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            [
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"text","layer":"0-1","style":"note","at":[10.0,20.0],"rotation_deg":30.0,"mirror_y":true,"value":"mirror"}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"dimension","layer":"0-1","style":"dim_100","p1":[0.0,0.0],"p2":[0.0,10.0],"offset":2.0,"text_rotation_deg":90.0,"text_mirror_y":true,"value":"10"}"#,
            ]
            .join("\n"),
        )
        .expect("mirrored entities should be writable");
        let project = cad_model::load_project(temp.path()).expect("fixture should load");

        let svg = render_project_svg(&project).expect("mirrored entities should render");

        assert_eq!(svg.matches("transform=\"matrix(").count(), 2);
        assert!(svg.contains("x1=\"-2\" x2=\"-2\""));
        assert!(svg.contains("data-bbox="));
    }

    #[test]
    fn block_rendering_uses_base_point_and_keeps_children_non_interactive() {
        let temp = fixture_project();
        write(
            temp.path().join("blocks/door_910/definition.toml"),
            "schema_version = \"0.3\"\nname = \"Door\"\nbase_point = [10.0, 20.0]\n",
        )
        .expect("block definition");
        write(
            temp.path().join("blocks/door_910/entities.ndjson"),
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000099","type":"line","layer":"0-1","p1":[10.0,20.0],"p2":[20.0,20.0]}"#,
        )
        .expect("block entities");
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000004","type":"block_ref","layer":"0-1","block":"door_910","at":[100.0,200.0],"rotation_deg":0.0,"scale":2.0}"#,
        )
        .expect("block reference");
        let project = cad_model::load_project(temp.path()).expect("fixture should load");

        let svg = render_project_svg(&project).expect("block should render");

        assert!(
            svg.contains(
                "transform=\"translate(100 -200) rotate(0) scale(2 2) translate(-10 20)\""
            )
        );
        assert!(svg.contains("data-bbox=\"100,200,120,200\""));
        assert!(svg.contains("data-block-child-id=\"ent_01JZ0000000000000000000099\""));
        assert!(!svg.contains("data-entity-id=\"ent_01JZ0000000000000000000099\""));
    }

    #[test]
    fn hatch_loops_share_one_evenodd_path() {
        let temp = fixture_project();
        write(
            temp.path().join("drawings/plan_1f/entities.ndjson"),
            r##"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000008","type":"hatch","layer":"0-1","loops":[[[0.0,0.0],[10.0,0.0],[10.0,10.0],[0.0,10.0]],[[2.0,2.0],[2.0,8.0],[8.0,8.0],[8.0,2.0]]],"pattern":"solid","angle_deg":0.0,"scale":1.0,"fill":"jw_black"}"##,
        )
        .expect("hatch entity");
        let project = cad_model::load_project(temp.path()).expect("fixture should load");

        let svg = render_project_svg(&project).expect("hatch should render");

        assert_eq!(svg.matches("fill-rule=\"evenodd\"").count(), 1);
        let path = svg
            .split("fill-rule=\"evenodd\"")
            .next()
            .expect("hatch path");
        assert!(path.matches('M').count() >= 2);
    }

    fn fixture_project() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("tempdir should be created");
        create_dir_all(temp.path().join("rules")).expect("rules dir should be created");
        create_dir_all(temp.path().join("drawings/plan_1f"))
            .expect("drawing dir should be created");
        create_dir_all(temp.path().join("blocks/door_910")).expect("block dir should be created");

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
            [
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000000","type":"line","layer":"0-1","p1":[0.0,0.0],"p2":[910.0,0.0]}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000001","type":"arc","layer":"0-1","center":[0.0,0.0],"radius":500.0,"start_deg":0.0,"end_deg":90.0}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000002","type":"text","layer":"0-1","style":"note","at":[100.0,200.0],"rotation_deg":0.0,"value":"note"}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000003","type":"dimension","layer":"0-1","style":"dim_100","p1":[0.0,0.0],"p2":[910.0,0.0],"offset":120.0,"value":null}"#,
                r#"{"schema_version":"0.3","id":"ent_01JZ0000000000000000000004","type":"block_ref","layer":"0-1","block":"door_910","at":[455.0,0.0],"rotation_deg":0.0,"scale":1.0}"#,
            ]
            .join("\n"),
        )
        .expect("entities NDJSON should be writable");

        temp
    }
}
