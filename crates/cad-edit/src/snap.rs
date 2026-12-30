//! Spatial R-tree snap index for CAD drawings.

use super::{EditError, EditResult, geometry_edit};
use cad_model::{Entity, Point, ProjectSource};
use geo::{
    Coord, Line,
    line_intersection::{LineIntersection, line_intersection},
};
use rstar::{AABB, RTree, RTreeObject};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SnapKind {
    Endpoint,
    Midpoint,
    Intersection,
    Center,
    Quadrant,
    Nearest,
    Perpendicular,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SnapCandidate {
    pub kind: SnapKind,
    pub point: Point,
    pub distance: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SnapSegment {
    pub(crate) start: Point,
    pub(crate) end: Point,
}

impl RTreeObject for SnapSegment {
    type Envelope = AABB<Point>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [
                self.start[0].min(self.end[0]),
                self.start[1].min(self.end[1]),
            ],
            [
                self.start[0].max(self.end[0]),
                self.start[1].max(self.end[1]),
            ],
        )
    }
}

pub struct SnapIndex {
    segments: RTree<SnapSegment>,
    points: Vec<(SnapKind, Point)>,
    point_index: RTree<rstar::primitives::GeomWithData<Point, usize>>,
    geometry: Vec<Entity>,
    geometry_index:
        RTree<rstar::primitives::GeomWithData<rstar::primitives::Rectangle<Point>, usize>>,
}

impl SnapIndex {
    pub fn build(project: &ProjectSource, drawing: &str) -> EditResult<Self> {
        let drawing = project
            .drawings
            .iter()
            .find(|candidate| candidate.name == drawing)
            .ok_or_else(|| EditError::DrawingNotFound(drawing.to_owned()))?;
        let mut segments = Vec::new();
        let mut points = Vec::new();
        for record in &drawing.entities {
            if !layer_visible(project, record.entity.layer()) {
                continue;
            }
            append_segments(&record.entity, &mut segments);
            append_direct_snap_points(&record.entity, &mut points);
        }
        for segment in &segments {
            points.push((SnapKind::Endpoint, segment.start));
            points.push((SnapKind::Endpoint, segment.end));
            points.push((SnapKind::Midpoint, midpoint(segment.start, segment.end)));
        }
        let mut seen = BTreeSet::new();
        points.retain(|(kind, point)| seen.insert((*kind, point[0].to_bits(), point[1].to_bits())));
        let geometry = drawing
            .entities
            .iter()
            .filter(|r| {
                layer_visible(project, r.entity.layer())
                    && matches!(
                        r.entity,
                        Entity::Line { .. }
                            | Entity::Polyline { .. }
                            | Entity::Circle { .. }
                            | Entity::Arc { .. }
                    )
            })
            .map(|r| r.entity.clone())
            .collect::<Vec<_>>();
        let point_index = RTree::bulk_load(
            points
                .iter()
                .enumerate()
                .map(|(i, (_, point))| rstar::primitives::GeomWithData::new(*point, i))
                .collect(),
        );
        let geometry_index = RTree::bulk_load(
            geometry
                .iter()
                .enumerate()
                .filter_map(|(i, entity)| {
                    cad_model::entity_bbox(entity).map(|bbox| {
                        rstar::primitives::GeomWithData::new(
                            rstar::primitives::Rectangle::from_corners(bbox.min, bbox.max),
                            i,
                        )
                    })
                })
                .collect(),
        );
        Ok(Self {
            segments: RTree::bulk_load(segments),
            points,
            point_index,
            geometry,
            geometry_index,
        })
    }

    #[must_use]
    pub fn query(&self, point: Point, tolerance: f64, modes: &[SnapKind]) -> Option<SnapCandidate> {
        self.query_with_reference(point, tolerance, modes, None)
    }

    #[must_use]
    pub fn query_with_reference(
        &self,
        point: Point,
        tolerance: f64,
        modes: &[SnapKind],
        reference: Option<Point>,
    ) -> Option<SnapCandidate> {
        if tolerance <= 0.0 || !tolerance.is_finite() {
            return None;
        }
        let enabled = modes.iter().copied().collect::<BTreeSet<_>>();
        let envelope = AABB::from_corners(
            [point[0] - tolerance, point[1] - tolerance],
            [point[0] + tolerance, point[1] + tolerance],
        );
        let mut point_indices = self
            .point_index
            .locate_in_envelope_intersecting(envelope)
            .map(|entry| entry.data)
            .collect::<Vec<_>>();
        point_indices.sort_unstable();
        let mut candidates = point_indices
            .into_iter()
            .map(|i| &self.points[i])
            .filter(|(kind, _)| enabled.contains(kind))
            .filter_map(|(kind, candidate)| snap_candidate(*kind, *candidate, point, tolerance))
            .collect::<Vec<_>>();
        let mut geometry_indices = self
            .geometry_index
            .locate_in_envelope_intersecting(envelope)
            .map(|entry| entry.data)
            .collect::<Vec<_>>();
        geometry_indices.sort_unstable();
        let local_geometry = geometry_indices
            .into_iter()
            .map(|i| &self.geometry[i])
            .collect::<Vec<_>>();
        if enabled.contains(&SnapKind::Intersection) {
            for left in 0..local_geometry.len() {
                for right in left + 1..local_geometry.len() {
                    if !matches!(
                        local_geometry[left],
                        Entity::Arc { .. } | Entity::Circle { .. }
                    ) && !matches!(
                        local_geometry[right],
                        Entity::Arc { .. } | Entity::Circle { .. }
                    ) {
                        continue;
                    }
                    if let Ok(hits) =
                        geometry_edit::intersections(local_geometry[left], local_geometry[right])
                    {
                        candidates.extend(hits.into_iter().filter_map(|p| {
                            snap_candidate(SnapKind::Intersection, p, point, tolerance)
                        }));
                    }
                }
            }
            let envelope = AABB::from_corners(
                [point[0] - tolerance, point[1] - tolerance],
                [point[0] + tolerance, point[1] + tolerance],
            );
            let local = self
                .segments
                .locate_in_envelope_intersecting(envelope)
                .copied()
                .collect::<Vec<_>>();
            for left in 0..local.len() {
                for right in left + 1..local.len() {
                    if let Some(intersection) = segment_intersection(local[left], local[right])
                        && let Some(candidate) =
                            snap_candidate(SnapKind::Intersection, intersection, point, tolerance)
                    {
                        candidates.push(candidate);
                    }
                }
            }
        }
        if enabled.contains(&SnapKind::Nearest) || enabled.contains(&SnapKind::Perpendicular) {
            for entity in &local_geometry {
                if enabled.contains(&SnapKind::Nearest)
                    && let Some(p) = geometry_edit::nearest_curve_point(entity, point)
                    && let Some(candidate) = snap_candidate(SnapKind::Nearest, p, point, tolerance)
                {
                    candidates.push(candidate);
                }
                if enabled.contains(&SnapKind::Perpendicular)
                    && let Some(reference) = reference
                    && let Some(p) = geometry_edit::perpendicular_curve_point(entity, reference)
                    && let Some(candidate) =
                        snap_candidate(SnapKind::Perpendicular, p, point, tolerance)
                {
                    candidates.push(candidate);
                }
            }
            let envelope = AABB::from_corners(
                [point[0] - tolerance, point[1] - tolerance],
                [point[0] + tolerance, point[1] + tolerance],
            );
            for segment in self.segments.locate_in_envelope_intersecting(envelope) {
                if enabled.contains(&SnapKind::Nearest)
                    && let Some(candidate) = snap_candidate(
                        SnapKind::Nearest,
                        nearest_point_on_segment(point, *segment),
                        point,
                        tolerance,
                    )
                {
                    candidates.push(candidate);
                }
                if enabled.contains(&SnapKind::Perpendicular)
                    && let Some(reference) = reference
                    && let Some(candidate) = snap_candidate(
                        SnapKind::Perpendicular,
                        nearest_point_on_segment(reference, *segment),
                        point,
                        tolerance,
                    )
                {
                    candidates.push(candidate);
                }
            }
        }
        let compare_distance = |left: &SnapCandidate, right: &SnapCandidate| {
            left.distance
                .partial_cmp(&right.distance)
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        candidates
            .iter()
            .filter(|candidate| candidate.kind != SnapKind::Nearest)
            .min_by(|left, right| compare_distance(left, right))
            .cloned()
            .or_else(|| candidates.into_iter().min_by(compare_distance))
    }
}

pub(crate) fn layer_visible(project: &ProjectSource, layer_id: &str) -> bool {
    project.layers.layers.get(layer_id).is_some_and(|layer| {
        layer.visible
            && layer
                .group
                .as_ref()
                .and_then(|group| project.layers.groups.get(group))
                .is_none_or(|group| group.visible)
    })
}

fn append_segments(entity: &Entity, output: &mut Vec<SnapSegment>) {
    match entity {
        Entity::Line { p1, p2, .. } | Entity::Dimension { p1, p2, .. } => {
            output.push(SnapSegment {
                start: *p1,
                end: *p2,
            });
        }
        Entity::Polyline { points, closed, .. } => {
            output.extend(points.windows(2).map(|pair| SnapSegment {
                start: pair[0],
                end: pair[1],
            }));
            if *closed && points.len() > 2 {
                output.push(SnapSegment {
                    start: *points.last().expect("nonempty"),
                    end: points[0],
                });
            }
        }
        Entity::Solid { points, .. } => {
            output.extend(points.windows(2).map(|pair| SnapSegment {
                start: pair[0],
                end: pair[1],
            }));
            if points.len() > 2 {
                output.push(SnapSegment {
                    start: *points.last().expect("nonempty"),
                    end: points[0],
                });
            }
        }
        _ => {}
    }
}

fn append_direct_snap_points(entity: &Entity, output: &mut Vec<(SnapKind, Point)>) {
    match entity {
        Entity::Arc {
            center,
            radius,
            start_deg,
            end_deg,
            ..
        } => {
            output.push((SnapKind::Center, *center));
            output.push((
                SnapKind::Endpoint,
                polar_point(*center, *radius, *start_deg),
            ));
            output.push((SnapKind::Endpoint, polar_point(*center, *radius, *end_deg)));
            output.push((
                SnapKind::Midpoint,
                polar_point(*center, *radius, (*start_deg + *end_deg) / 2.0),
            ));
            for angle in [0.0, 90.0, 180.0, 270.0] {
                if angle_on_arc(angle, *start_deg, *end_deg) {
                    output.push((SnapKind::Quadrant, polar_point(*center, *radius, angle)));
                }
            }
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
            output.push((SnapKind::Center, *center));
            output.push((
                SnapKind::Endpoint,
                cad_model::ellipse_point(*center, *radius_x, *radius_y, *rotation_deg, *start_deg),
            ));
            output.push((
                SnapKind::Endpoint,
                cad_model::ellipse_point(*center, *radius_x, *radius_y, *rotation_deg, *end_deg),
            ));
            output.push((
                SnapKind::Midpoint,
                cad_model::ellipse_point(
                    *center,
                    *radius_x,
                    *radius_y,
                    *rotation_deg,
                    (*start_deg + *end_deg) / 2.0,
                ),
            ));
            for angle in [0.0, 90.0, 180.0, 270.0] {
                if angle_on_arc(angle, *start_deg, *end_deg) {
                    output.push((
                        SnapKind::Quadrant,
                        cad_model::ellipse_point(
                            *center,
                            *radius_x,
                            *radius_y,
                            *rotation_deg,
                            angle,
                        ),
                    ));
                }
            }
        }
        Entity::Circle { center, radius, .. } => {
            output.push((SnapKind::Center, *center));
            for angle in [0.0, 90.0, 180.0, 270.0] {
                output.push((SnapKind::Quadrant, polar_point(*center, *radius, angle)));
            }
        }
        Entity::Point { at, .. } => {
            output.push((SnapKind::Endpoint, *at));
        }
        Entity::Text { at, .. } | Entity::BlockRef { at, .. } => {
            output.push((SnapKind::Endpoint, *at));
        }
        _ => {}
    }
}

pub(crate) fn polar_point(center: Point, radius: f64, degrees: f64) -> Point {
    let radians = degrees.to_radians();
    [
        center[0] + radius * radians.cos(),
        center[1] + radius * radians.sin(),
    ]
}

fn midpoint(left: Point, right: Point) -> Point {
    [(left[0] + right[0]) / 2.0, (left[1] + right[1]) / 2.0]
}

pub(crate) fn angle_on_arc(angle: f64, start: f64, end: f64) -> bool {
    const ANGLE_EPSILON: f64 = 1.0e-9;
    let normalize = |value: f64| value.rem_euclid(360.0);
    let sweep = end - start;
    if sweep.abs() >= 360.0 - ANGLE_EPSILON {
        return true;
    }
    if sweep >= 0.0 {
        normalize(angle - start) <= sweep + ANGLE_EPSILON
    } else {
        normalize(start - angle) <= -sweep + ANGLE_EPSILON
    }
}

pub(crate) fn nearest_point_on_segment(point: Point, segment: SnapSegment) -> Point {
    let delta = [
        segment.end[0] - segment.start[0],
        segment.end[1] - segment.start[1],
    ];
    let length_squared = delta[0] * delta[0] + delta[1] * delta[1];
    if length_squared <= f64::EPSILON {
        return segment.start;
    }
    let projection = ((point[0] - segment.start[0]) * delta[0]
        + (point[1] - segment.start[1]) * delta[1])
        / length_squared;
    let t = projection.clamp(0.0, 1.0);
    [
        segment.start[0] + t * delta[0],
        segment.start[1] + t * delta[1],
    ]
}

fn snap_candidate(
    kind: SnapKind,
    candidate: Point,
    point: Point,
    tolerance: f64,
) -> Option<SnapCandidate> {
    let distance = ((candidate[0] - point[0]).powi(2) + (candidate[1] - point[1]).powi(2)).sqrt();
    (distance <= tolerance).then_some(SnapCandidate {
        kind,
        point: candidate,
        distance,
    })
}

fn segment_intersection(left: SnapSegment, right: SnapSegment) -> Option<Point> {
    let line = |segment: SnapSegment| {
        Line::new(
            Coord {
                x: segment.start[0],
                y: segment.start[1],
            },
            Coord {
                x: segment.end[0],
                y: segment.end[1],
            },
        )
    };
    match line_intersection(line(left), line(right))? {
        LineIntersection::SinglePoint { intersection, .. } => {
            Some([intersection.x, intersection.y])
        }
        LineIntersection::Collinear { .. } => None,
    }
}
