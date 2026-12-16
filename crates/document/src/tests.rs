use super::*;

fn end(piece: u64, connector: usize) -> Option<EndRef> {
    Some(EndRef { piece, connector })
}

/// Add a piece; `to` attaches it by connector 0.
fn add(doc: &mut Document, system: &str, article: &str, to: Option<EndRef>) -> PieceView {
    doc.add_piece(system, article, to, None, None, None).unwrap()
}

/// A straight run of `n` Märklin C 24188 pieces.
fn run(doc: &mut Document, n: usize) -> Vec<u64> {
    let mut ids = vec![add(doc, "marklin-c", "24188", None).id];
    for _ in 1..n {
        let last = *ids.last().unwrap();
        ids.push(add(doc, "marklin-c", "24188", end(last, 1)).id);
    }
    ids
}

#[test]
fn build_a_turnout_with_a_siding() {
    let mut doc = Document::new();
    let t = add(&mut doc, "marklin-c", "24611", None);
    assert_eq!(t.connectors.len(), 3);
    let main = add(&mut doc, "marklin-c", "24188", end(t.id, 1));
    let siding = doc
        .add_piece("marklin-c", "24224", end(t.id, 2), Some(1), None, None)
        .unwrap();
    // The counter-curve brings the siding back parallel, 77.5 mm across.
    let siding_end = &siding.connectors[0];
    assert!((siding_end.heading_deg).abs() < 0.1, "{siding_end:?}");
    assert!((siding_end.y - 77.5).abs() < 0.2, "{siding_end:?}");
    assert_eq!(main.connectors[0].joined_to, end(t.id, 1));

    let view = doc.layout_view();
    assert_eq!(view.pieces.len(), 3);
    assert_eq!(view.open_ends.len(), 3);
    assert!(view.unsaved_changes);
}

#[test]
fn errors_explain_how_to_recover() {
    let mut doc = Document::new();
    assert!(matches!(
        doc.add_piece("nope", "1", None, None, None, None),
        Err(OpError::UnknownSystem(_))
    ));
    let a = add(&mut doc, "marklin-k", "2200", None);
    assert!(matches!(
        doc.add_piece("marklin-k", "2200", None, None, None, None),
        Err(OpError::NeedPlacement)
    ));
    add(&mut doc, "marklin-k", "2200", end(a.id, 1));
    let err = doc
        .add_piece("marklin-k", "2200", end(a.id, 1), None, None, None)
        .unwrap_err();
    assert!(matches!(err, OpError::ConnectorInUse { .. }));
    assert!(err.to_string().contains("get_layout"));
}

#[test]
fn placement_puts_connector_0_at_the_point() {
    let mut doc = Document::new();
    let p = doc
        .add_piece(
            "marklin-c",
            "24188",
            None,
            None,
            Some(Placement {
                x: 100.0,
                y: 50.0,
                rotation_deg: 90.0,
            }),
            None,
        )
        .unwrap();
    assert_eq!((p.connectors[0].x, p.connectors[0].y), (100.0, 50.0));
    assert_eq!((p.connectors[1].x, p.connectors[1].y), (100.0, 238.3));
}

#[test]
fn deleting_reports_the_freed_neighbour_end() {
    let mut doc = Document::new();
    let ids = run(&mut doc, 3);
    // Delete the last piece: the middle one's far end comes free.
    let r = doc.delete_pieces(&[ids[2]]).unwrap();
    assert_eq!(
        r.freed_ends,
        vec![EndRef {
            piece: ids[1],
            connector: 1
        }]
    );
    // And again, in succession.
    let r = doc.delete_pieces(&[ids[1]]).unwrap();
    assert_eq!(
        r.freed_ends,
        vec![EndRef {
            piece: ids[0],
            connector: 1
        }]
    );
}

#[test]
fn heights_ramp_between_hard_set_pieces() {
    let mut doc = Document::new();
    let ids = run(&mut doc, 5);
    doc.set_height_rules(Some(10.0), None);
    doc.set_piece_heights(&[ids[0]], Some(0.0)).unwrap();
    doc.set_piece_heights(&[ids[4]], Some(30.0)).unwrap();
    let mid = doc.piece_view(ids[2]).unwrap();
    assert!((mid.connectors[0].z - 10.0).abs() < 0.01, "{mid:?}");
    assert!((mid.connectors[1].z - 20.0).abs() < 0.01);
    assert!((mid.grade_percent - 10.0 / 1.883).abs() < 0.01);
    assert!(doc.layout_view().conflicts.is_empty());

    // Tighten the rules: the ramp is now too steep.
    doc.set_height_rules(Some(3.0), None);
    let conflicts = doc.layout_view().conflicts;
    assert_eq!(conflicts.iter().filter(|c| c.kind == "too_steep").count(), 3);

    // Clearing a hard-set height levels the track again.
    doc.set_piece_heights(&[ids[4]], None).unwrap();
    assert_eq!(doc.piece_view(ids[3]).unwrap().connectors[1].z, 0.0);
}

#[test]
fn locked_layers_refuse_edits() {
    let mut doc = Document::new();
    let p = add(&mut doc, "marklin-c", "24188", None);
    doc.update_layer(
        p.layer,
        &LayerChanges {
            locked: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(doc.delete_pieces(&[p.id]), Err(OpError::LayerLocked(_))));
    assert!(matches!(doc.flip_piece(p.id), Err(OpError::LayerLocked(_))));
}

#[test]
fn layers_hold_the_right_things() {
    let mut doc = Document::new();
    let p = add(&mut doc, "marklin-c", "24188", None);
    let hidden = doc
        .create_layer("Hidden yard", LayerKindView::Track, None)
        .unwrap();
    doc.move_pieces_to_layer(&[p.id], hidden.id).unwrap();
    assert_eq!(doc.piece_view(p.id).unwrap().layer, hidden.id);

    let benchwork = doc.layout_view().layers[0].clone();
    assert_eq!(benchwork.kind, LayerKindView::Below);
    assert!(matches!(
        doc.move_pieces_to_layer(&[p.id], benchwork.id),
        Err(OpError::WrongLayerKind { .. })
    ));

    // Deleting a layer with pieces needs somewhere to put them.
    assert!(matches!(
        doc.delete_layer(hidden.id, None),
        Err(OpError::LayerNotEmpty { .. })
    ));
    let track = doc.layout().default_track_layer().0;
    doc.delete_layer(hidden.id, Some(track)).unwrap();
    assert_eq!(doc.piece_view(p.id).unwrap().layer, track);
    assert!(matches!(
        doc.delete_layer(track, None),
        Err(OpError::LastTrackLayer)
    ));
}

#[test]
fn blocks_group_pieces() {
    let mut doc = Document::new();
    let ids = run(&mut doc, 4);
    let a = doc.create_block(Some("Station"), &ids[..2], None).unwrap();
    let b = doc.create_block(None, &ids[2..], None).unwrap();
    assert_eq!(a.pieces, ids[..2]);
    assert_eq!(b.name, "Block 2");
    assert_ne!(a.color, b.color);
    assert!((a.length_mm - 2.0 * 188.3).abs() < 0.01);

    // Moving a piece to another block takes it out of the first.
    doc.set_pieces_block(&[ids[1]], Some(b.id)).unwrap();
    assert_eq!(doc.block_view(BlockId(a.id)).pieces, vec![ids[0]]);

    doc.delete_block(b.id).unwrap();
    assert_eq!(doc.piece_view(ids[1]).unwrap().block, None);
}

#[test]
fn shapes_go_on_drawing_layers() {
    let mut doc = Document::new();
    let rect = ShapeGeometry::Rect {
        x1: 0.0,
        y1: 0.0,
        x2: 1200.0,
        y2: 600.0,
    };
    let s = doc.add_shape(None, &rect, &ShapeStyle::default()).unwrap();
    let view = doc.layout_view();
    assert_eq!(view.layers[0].id, s.layer, "defaults to the benchwork layer");
    assert_eq!(s.stroke, view.layers[0].color);

    let track = doc.layout().default_track_layer().0;
    assert!(matches!(
        doc.add_shape(Some(track), &rect, &ShapeStyle::default()),
        Err(OpError::WrongLayerKind { .. })
    ));
    let bad = ShapeGeometry::Polygon {
        points: vec![[0.0, 0.0], [1.0, 1.0]],
    };
    assert!(matches!(
        doc.add_shape(None, &bad, &ShapeStyle::default()),
        Err(OpError::InvalidShape(_))
    ));

    let s = doc
        .update_shape(
            s.id,
            None,
            &ShapeStyle {
                fill: Some("#336699".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(s.fill.as_deref(), Some("#336699"));
    doc.delete_shapes(&[s.id]).unwrap();
    assert!(doc.layout_view().shapes.is_empty());
}

#[test]
fn parts_list_counts_articles() {
    let mut doc = Document::new();
    let ids = run(&mut doc, 3);
    add(&mut doc, "marklin-c", "24130", end(ids[2], 1));
    let parts = doc.parts_list();
    assert_eq!(parts.len(), 2);
    let straight = parts.iter().find(|p| p.article == "24188").unwrap();
    assert_eq!(straight.count, 3);
    assert_eq!(straight.name, "Straight 188.3 mm");
}

#[test]
fn save_and_open_round_trip() {
    let dir = std::env::temp_dir().join(format!("railcraft-doc-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.railcraft");

    let mut doc = Document::new();
    let p = add(&mut doc, "marklin-c", "24130", None);
    doc.set_piece_heights(&[p.id], Some(42.0)).unwrap();
    doc.create_block(Some("B"), &[p.id], None).unwrap();
    doc.save(Some(&path)).unwrap();
    assert!(!doc.layout_view().unsaved_changes);

    let mut other = Document::new();
    let view = other.open(&path).unwrap();
    assert_eq!(view.pieces.len(), 1);
    assert_eq!(view.pieces[0].article, "24130");
    assert_eq!(view.pieces[0].height_mm, Some(42.0));
    assert_eq!(view.blocks[0].pieces, vec![p.id]);
    std::fs::remove_dir_all(&dir).ok();
}
