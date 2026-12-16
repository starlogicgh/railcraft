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
    assert_eq!(view.layers[0].id, s.layer, "defaults to the first drawing layer");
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

fn open_end_heading(doc: &Document, piece: u64) -> f64 {
    doc.layout_view()
        .open_ends
        .iter()
        .find(|e| e.piece == piece)
        .expect("an open end")
        .heading_deg
}

#[test]
fn a_curve_on_a_curve_keeps_bending_the_same_way() {
    let mut doc = Document::new();
    let a = add(&mut doc, "marklin-c", "24130", None);
    let b = add(&mut doc, "marklin-c", "24130", end(a.id, 1));
    assert!(
        (open_end_heading(&doc, b.id) - 60.0).abs() < 0.01,
        "left stays left"
    );
    // Turn right explicitly once...
    let c = doc
        .add_piece("marklin-c", "24130", end(b.id, 1), Some(1), None, None)
        .unwrap();
    assert!((open_end_heading(&doc, c.id) - 30.0).abs() < 0.01);
    // ...and the next curve follows to the right by itself.
    let d = add(&mut doc, "marklin-c", "24130", end(c.id, 0));
    assert!(open_end_heading(&doc, d.id).abs() < 0.01, "right stays right");
    // A curve after a straight still turns left by default.
    let s = add(&mut doc, "marklin-c", "24188", end(d.id, 0));
    let e = add(&mut doc, "marklin-c", "24130", end(s.id, 1));
    assert!((open_end_heading(&doc, e.id) - 30.0).abs() < 0.01);
}

fn place(doc: &mut Document, article: &str, x: f64, y: f64, rotation_deg: f64) -> PieceView {
    doc.add_piece(
        "marklin-c",
        article,
        None,
        None,
        Some(Placement { x, y, rotation_deg }),
        None,
    )
    .unwrap()
}

#[test]
fn connect_ends_fills_an_offset_with_track() {
    let mut doc = Document::new();
    let a = place(&mut doc, "24188", 0.0, 0.0, 0.0);
    let b = place(&mut doc, "24188", 900.0, 77.5, 0.0);
    let from = EndRef {
        piece: a.id,
        connector: 1,
    };
    let to = EndRef {
        piece: b.id,
        connector: 0,
    };

    let plan = doc.plan_connection(from, to, None).unwrap();
    assert_eq!(plan.system, "marklin-c");
    assert!(plan.gap_mm <= 1.0, "{plan:?}");
    assert!(!plan.pieces.is_empty());
    assert_eq!(doc.layout().pieces.len(), 2, "planning changes nothing");

    let result = doc.connect_ends(from, to, None).unwrap();
    assert!(result.joined, "{result:?}");
    assert_eq!(result.pieces.len(), plan.pieces.len());
    // Only the two outer ends are left open.
    let open = doc.layout_view().open_ends;
    assert_eq!(open.len(), 2, "{open:?}");
}

#[test]
fn connect_ends_explains_an_impossible_heading() {
    // The generic system only has 15° and 30° curves: 17° can't be made.
    let mut doc = Document::new();
    let a = place(&mut doc, "24188", 0.0, 0.0, 0.0);
    let b = place(&mut doc, "24188", 900.0, 300.0, 17.0);
    let err = doc
        .plan_connection(
            EndRef {
                piece: a.id,
                connector: 1,
            },
            EndRef {
                piece: b.id,
                connector: 0,
            },
            Some("generic-h0"),
        )
        .unwrap_err();
    assert!(matches!(err, OpError::NoConnection(_)));
    assert!(err.to_string().contains("heading"), "{err}");
}

#[test]
fn benchwork_follows_the_track() {
    let mut doc = Document::new();
    assert!(doc.benchwork().parts.is_empty(), "off by default");
    let a = add(&mut doc, "marklin-c", "24188", None);
    let mut last = a;
    for _ in 0..7 {
        last = add(&mut doc, "marklin-c", "24188", end(last.id, 1));
    }
    let view = doc
        .set_benchwork(BenchworkChanges {
            enabled: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(view.modules.len(), 2, "{:?}", view.modules);
    assert!(view.cut_list.iter().any(|c| c.part == "Top" && c.count == 2));
    assert!(view.timber.iter().any(|t| t.metres > 1.0));

    // More track: the benchwork grows by itself.
    for _ in 0..6 {
        last = add(&mut doc, "marklin-c", "24188", end(last.id, 1));
    }
    assert_eq!(doc.benchwork_view(false).modules.len(), 3);

    // Settings are checked and saved with the layout.
    assert!(matches!(
        doc.set_benchwork(BenchworkChanges {
            joist_spacing: Some(-1.0),
            ..Default::default()
        }),
        Err(OpError::InvalidSetting(_))
    ));
    let grid = doc
        .set_benchwork(BenchworkChanges {
            style: Some(railcraft_core::BenchStyle::OpenGrid),
            ..Default::default()
        })
        .unwrap();
    assert!(grid.cut_list.iter().any(|c| c.part == "Riser"));
    assert!(grid.cut_list.iter().all(|c| c.part != "Top"));
    let parts = doc.benchwork_view(true).parts.unwrap();
    assert_eq!(parts.len(), grid.part_count);
}

#[test]
fn bridge_pieces_get_no_benchwork_and_widths_are_set() {
    let mut doc = Document::new();
    let mut last = add(&mut doc, "marklin-k", "2200", None);
    let first = last.id;
    for _ in 0..5 {
        last = add(&mut doc, "marklin-k", "2200", end(last.id, 1));
    }
    let bridge = doc.layout().pieces[2].id.0;
    doc.set_benchwork(BenchworkChanges {
        enabled: Some(true),
        style: Some(railcraft_core::BenchStyle::OpenGrid),
        roadbed_width: Some(60.0),
        trackbed_width: Some(45.0),
        ..Default::default()
    })
    .unwrap();
    let under = |doc: &Document, id: u64| {
        doc.benchwork()
            .parts
            .iter()
            .filter(|p| p.pieces.iter().any(|x| x.0 == id))
            .count()
    };
    assert!(under(&doc, bridge) > 0);
    for p in doc.benchwork_view(true).parts.unwrap() {
        match p.kind {
            railcraft_core::BenchPartKind::Riser => {
                assert!((p.width - 60.0).abs() < 0.01, "riser {}", p.width)
            }
            railcraft_core::BenchPartKind::Trackbed => {
                assert!((p.width - 45.0).abs() < 0.01, "cork {}", p.width)
            }
            _ => {}
        }
    }

    doc.set_track_support(&[bridge], TrackSupport::None).unwrap();
    assert_eq!(under(&doc, bridge), 0, "nothing under the bridge piece");
    assert!(under(&doc, first) > 0, "the rest is still carried");
    assert_eq!(doc.piece_view(bridge).unwrap().support, TrackSupport::None);
    assert!(matches!(
        doc.set_benchwork(BenchworkChanges {
            roadbed_width: Some(3.0),
            ..Default::default()
        }),
        Err(OpError::InvalidSetting(_))
    ));

    // Saved and loaded with the layout.
    let path = std::env::temp_dir().join(format!("railcraft-bridge-{}.railcraft", std::process::id()));
    doc.save(Some(&path)).unwrap();
    let mut other = Document::new();
    other.open(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(other.piece_view(bridge).unwrap().support, TrackSupport::None);
    assert_eq!(other.layout().benchwork.roadbed_width, Some(60.0));
    assert_eq!(under(&other, bridge), 0);
}

#[test]
fn benchwork_gets_its_own_layers_and_trackbed() {
    let mut doc = Document::new();
    // K track gets cork underlay by default; C track has its own bed.
    let mut last = add(&mut doc, "marklin-k", "2200", None);
    for _ in 0..3 {
        last = add(&mut doc, "marklin-k", "2200", end(last.id, 1));
    }
    let view = doc
        .set_benchwork(BenchworkChanges {
            enabled: Some(true),
            ..Default::default()
        })
        .unwrap();
    let cork = view.cut_list.iter().find(|c| c.part == "Trackbed").expect("cork");
    assert!((cork.length_mm - 720.0).abs() < 2.0, "{cork:?}");

    let layers = doc.layout_view().layers;
    let generated: Vec<&str> = layers
        .iter()
        .filter(|l| l.generated.is_some())
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(generated, ["Frame", "Table top", "Risers", "Roadbed", "Trackbed"]);
    let top = layers.iter().find(|l| l.name == "Table top").unwrap();
    assert!(top.items > 0);

    // Generated layers can't be drawn on or deleted; drawings still default
    // to the user's own layer.
    let rect = ShapeGeometry::Rect {
        x1: 0.0,
        y1: 0.0,
        x2: 100.0,
        y2: 100.0,
    };
    assert!(matches!(
        doc.add_shape(Some(top.id), &rect, &ShapeStyle::default()),
        Err(OpError::GeneratedLayer(_))
    ));
    assert!(matches!(
        doc.delete_layer(top.id, None),
        Err(OpError::GeneratedLayer(_))
    ));
    let shape = doc.add_shape(None, &rect, &ShapeStyle::default()).unwrap();
    assert_eq!(
        doc.layout()
            .layer(railcraft_core::LayerId(shape.layer))
            .unwrap()
            .name,
        "Base drawings"
    );

    // Hiding sticks across regeneration; switching off removes them.
    doc.update_layer(
        top.id,
        &LayerChanges {
            visible: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    doc.set_benchwork(BenchworkChanges {
        trackbed: Some(railcraft_core::TrackbedMode::Off),
        ..Default::default()
    })
    .unwrap();
    assert!(
        !doc.layout()
            .layer(railcraft_core::LayerId(top.id))
            .unwrap()
            .visible
    );
    assert!(
        doc.benchwork_view(false)
            .cut_list
            .iter()
            .all(|c| c.part != "Trackbed")
    );
    doc.set_benchwork(BenchworkChanges {
        enabled: Some(false),
        ..Default::default()
    })
    .unwrap();
    assert!(doc.layout_view().layers.iter().all(|l| l.generated.is_none()));
}

#[test]
fn text_labels_default_to_an_above_track_layer() {
    let mut doc = Document::new();
    let label = doc
        .add_shape(
            None,
            &ShapeGeometry::Text {
                x: 0.0,
                y: 0.0,
                text: "Station".into(),
                size: None,
            },
            &ShapeStyle::default(),
        )
        .unwrap();
    let layer = doc.layout().layer(railcraft_core::LayerId(label.layer)).unwrap();
    assert_eq!(layer.name, "Scenery");
}

#[test]
fn exports_the_model() {
    let mut doc = Document::new();
    let mut last = add(&mut doc, "marklin-c", "24188", None);
    for _ in 0..3 {
        last = add(&mut doc, "marklin-c", "24188", end(last.id, 1));
    }
    let dir = std::env::temp_dir().join(format!("railcraft-model-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // Without benchwork: just the track.
    let glb = doc.export_model(&dir.join("track.glb"), None, &[], true).unwrap();
    assert_eq!(glb.groups, [ModelGroup::Track]);
    assert!(std::fs::read(&glb.files[0]).unwrap().starts_with(b"glTF"));

    doc.set_benchwork(BenchworkChanges {
        enabled: Some(true),
        ..Default::default()
    })
    .unwrap();
    let obj = doc
        .export_model(
            &dir.join("bench"),
            Some(ModelFormat::Obj),
            &[ModelGroup::Frame, ModelGroup::Top],
            true,
        )
        .unwrap();
    assert_eq!(obj.groups, [ModelGroup::Frame, ModelGroup::Top]);
    assert_eq!(obj.files.len(), 2, "obj and mtl");
    assert!(obj.size_mm[2] > 900.0, "legs to the table top: {:?}", obj.size_mm);

    assert!(matches!(
        doc.export_model(&dir.join("x.stl"), None, &[], true),
        Err(OpError::Export(_))
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn legs_placed_by_hand_stay_put_when_an_edge_moves() {
    let mut doc = Document::new();
    let mut last = add(&mut doc, "marklin-c", "24188", None);
    for _ in 0..3 {
        last = add(&mut doc, "marklin-c", "24188", end(last.id, 1));
    }
    let m = doc
        .create_module(Some("Shelf"), -100.0, -150.0, 800.0, 150.0)
        .unwrap();
    let id = m.id.unwrap();
    let moved = doc.move_leg(id, 1, 300.0, 100.0).unwrap();
    assert!(moved.legs.contains(&[300.0, 100.0]), "{:?}", moved.legs);
    // The left edge moves out by 200 mm; the legs stay where they stand.
    let wider = doc
        .update_module(
            id,
            &ModuleChanges {
                x1: Some(-300.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(wider.x1, -300.0);
    assert_eq!(wider.legs, moved.legs);
    // A style and height of its own, and back to the layout's.
    let own = doc
        .update_module(
            id,
            &ModuleChanges {
                style: Some(ModuleStyle::OpenGrid),
                top_height: Some(850.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        (own.style, own.top_height, own.own_style),
        (benchwork::BenchStyle::OpenGrid, 850.0, true)
    );
    let back = doc
        .update_module(
            id,
            &ModuleChanges {
                style: Some(ModuleStyle::Layout),
                top_height: Some(0.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!back.own_style && !back.own_height);
    assert_eq!(back.top_height, doc.layout().benchwork.top_height);
    // Saved with the layout.
    assert_eq!(doc.layout().modules[0].legs.as_ref().map(Vec::len), Some(4));
}
