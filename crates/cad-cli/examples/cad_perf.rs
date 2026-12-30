//! One fresh process per sample so peak memory is attributable to this run.
use cad_edit::{SnapIndex, SnapKind};
use serde_json::json;
use std::time::Instant;

fn main() {
    let root = std::env::args_os().nth(1).expect("project path");
    let start = Instant::now();
    let project = cad_model::load_project(root).expect("valid fixture");
    let load_ms = start.elapsed().as_secs_f64() * 1000.;
    let drawing = &project.drawings[0];
    let count = drawing.entities.len();
    let start = Instant::now();
    let index = SnapIndex::build(&project, &drawing.name).unwrap();
    let index_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    for query in 0..1000 {
        let i = query * 7919 % count;
        let expected = [(i % 400) as f64 * 80., (i / 400) as f64 * 80.];
        let hit = index
            .query([expected[0] + 1., expected[1]], 2., &[SnapKind::Endpoint])
            .unwrap();
        assert_eq!(hit.point, expected);
    }
    let snap_us = start.elapsed().as_secs_f64() * 1_000_000. / 1000.;
    let start = Instant::now();
    let pdf = cad_render_pdf::render_drawing_pdf(&project, &drawing.name, None).unwrap();
    let pdf_ms = start.elapsed().as_secs_f64() * 1000.;
    assert!(pdf.starts_with(b"%PDF-"));
    println!(
        "{}",
        json!({ "load_ms":load_ms, "index_ms":index_ms, "snap_us":snap_us, "pdf_ms":pdf_ms })
    );
}
