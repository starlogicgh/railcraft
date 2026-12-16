use super::*;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("railcraft-roster-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trains.sqlite");
        for suffix in ["", "-wal", "-shm"] {
            std::fs::remove_file(format!("{}{suffix}", path.display())).ok();
        }
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            std::fs::remove_dir_all(dir).ok();
        }
    }
}

fn loco(name: &str) -> ItemInput {
    ItemInput {
        name: Some(name.into()),
        kind: Some(ItemKind::Locomotive),
        ..Default::default()
    }
}

fn car(name: &str, length: f64) -> ItemInput {
    ItemInput {
        name: Some(name.into()),
        kind: Some(ItemKind::Car),
        fields: ItemFields {
            length_mm: Some(length),
            ..Default::default()
        },
        ..Default::default()
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

#[test]
fn a_collection_is_a_marked_sqlite_file() {
    let t = Temp::new("file");
    let c = Collection::create(&t.0, "My trains").unwrap();
    assert_eq!(c.info().unwrap().name, "My trains");
    drop(c);
    // Plain SQLite, marked as ours.
    let raw = Connection::open(&t.0).unwrap();
    let app: i32 = raw
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    let version: i32 = raw
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!((app, version), (APPLICATION_ID, FORMAT_VERSION));
    drop(raw);
    assert!(matches!(
        Collection::create(&t.0, "Again"),
        Err(RosterError::FileExists(_))
    ));
    assert_eq!(Collection::open(&t.0).unwrap().info().unwrap().name, "My trains");

    // Someone else's SQLite file is refused.
    let other = t.0.with_file_name("other.sqlite");
    Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE x (a)")
        .unwrap();
    assert!(matches!(
        Collection::open(&other),
        Err(RosterError::NotACollection(_))
    ));
}

#[test]
fn a_locomotive_with_its_decoder_in_one_go() {
    let t = Temp::new("loco");
    let mut c = Collection::create(&t.0, "H0").unwrap();
    let input = ItemInput {
        fields: ItemFields {
            manufacturer: Some("Märklin".into()),
            article_number: Some("39xxx".into()),
            operator: Some("DB".into()),
            class: Some("BR 218".into()),
            length_mm: Some(188.0),
            price: Some(299.0),
            currency: Some("eur".into()),
            ..Default::default()
        },
        epochs: Some(vec!["IV".into(), "V".into(), "iv".into()]),
        ..loco("BR 218 434")
    };
    let decoder = DecoderInput {
        fields: DecoderFields {
            dcc_address: Some(212),
            ..Default::default()
        },
        functions: Some(vec![
            Function {
                number: 1,
                label: "Horn".into(),
                role: FunctionRole::Horn,
                behaviour: FunctionBehaviour::Momentary,
                duration_ms: None,
                icon: None,
            },
            Function {
                number: 0,
                label: "Lights".into(),
                role: FunctionRole::Headlights,
                behaviour: FunctionBehaviour::Toggle,
                duration_ms: None,
                icon: None,
            },
        ]),
        ..Default::default()
    };
    let item = c.add_item(&input, Some(&decoder)).unwrap();
    assert_eq!(item.fields.status, Some(Status::Owned));
    assert_eq!(item.fields.currency.as_deref(), Some("EUR"));
    assert_eq!(item.epochs, vec!["IV", "V"], "several epochs, no doubles");
    let d = &item.decoders[0];
    assert_eq!(d.fields.dcc_address, Some(212));
    assert_eq!(d.fields.dcc_long_address, Some(true), "above 127 is long");
    assert_eq!(d.protocols, vec![Protocol::Dcc]);
    assert_eq!(d.functions[0].number, 0, "sorted");
    assert!(item.driving.is_some());

    let list = c
        .list_items(&ItemFilter {
            address: Some(212),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].addresses, vec!["DCC 212"]);
    let found = c
        .list_items(&ItemFilter {
            text: Some("märklin 218".into()),
            epoch: Some("v".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(found.len(), 1);

    // Bad input is explained.
    let bad = DecoderInput {
        fields: DecoderFields {
            dcc_address: Some(20000),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(matches!(
        c.update_decoder(&d.id, &bad),
        Err(RosterError::Invalid(_))
    ));
    let info = c.info().unwrap();
    assert_eq!(info.value[0].currency, "EUR");
    assert_eq!(info.value[0].paid, 299.0);
}

#[test]
fn names_are_unique_but_can_change_and_fields_can_be_cleared() {
    let t = Temp::new("names");
    let mut c = Collection::create(&t.0, "H0").unwrap();
    let a = c.add_item(&loco("Taurus"), None).unwrap();
    assert!(matches!(
        c.add_item(&loco("taurus"), None),
        Err(RosterError::NameTaken(_))
    ));
    let input = ItemInput {
        name: Some("Taurus 1016".into()),
        fields: ItemFields {
            shop: Some("Shop".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let a2 = c.update_item(&a.id, &input).unwrap();
    assert_eq!((a2.id.as_str(), a2.name.as_str()), (a.id.as_str(), "Taurus 1016"));
    assert_eq!(c.find_item("taurus 1016").unwrap(), a.id);
    let cleared = c
        .update_item(
            &a.id,
            &ItemInput {
                clear: vec!["shop".into()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(cleared.fields.shop, None);
    let copy = c.duplicate_item(&a.id, None).unwrap();
    assert_eq!(copy.name, "Taurus 1016 (2)");
}

#[test]
fn sets_keep_order_and_totals() {
    let t = Temp::new("sets");
    let mut c = Collection::create(&t.0, "H0").unwrap();
    let l = c
        .add_item(
            &ItemInput {
                fields: ItemFields {
                    length_mm: Some(200.0),
                    detectable: Some(true),
                    ..Default::default()
                },
                ..loco("Loco")
            },
            None,
        )
        .unwrap();
    c.update_driving(
        &l.id,
        &DrivingFields {
            max_speed_kmh: Some(140.0),
            ..Default::default()
        },
        &[],
    )
    .unwrap();
    let a = c.add_item(&car("Coach A", 280.0), None).unwrap();
    let b = c.add_item(&car("Coach B", 280.0), None).unwrap();
    let station = c
        .add_item(
            &ItemInput {
                name: Some("Station".into()),
                kind: Some(ItemKind::Building),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let members = |ids: &[&str]| {
        ids.iter()
            .map(|i| MemberInput {
                item: (*i).into(),
                reversed: false,
            })
            .collect::<Vec<_>>()
    };
    let set = c
        .add_set(&SetInput {
            name: Some("IC".into()),
            members: Some(members(&[&l.id, &a.id, &b.id])),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(set.length_mm, 760.0);
    assert_eq!(set.powered, 1);
    assert_eq!(set.max_speed_kmh, Some(140.0));
    assert_eq!(set.undetectable, vec!["Coach A", "Coach B"]);
    // A vehicle can be in several sets; buildings can't.
    c.add_set(&SetInput {
        name: Some("Short".into()),
        members: Some(members(&[&l.id, &b.id])),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(c.item(&l.id).unwrap().sets.len(), 2);
    assert!(
        c.add_set(&SetInput {
            name: Some("Odd".into()),
            members: Some(members(&[&station.id])),
            ..Default::default()
        })
        .is_err()
    );
    // Deleting a coach closes the gap.
    c.delete_items(std::slice::from_ref(&a.id)).unwrap();
    let set = c.set(&set.id).unwrap();
    assert_eq!(
        set.members
            .iter()
            .map(|m| (m.position, m.name.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "Loco"), (2, "Coach B")]
    );
}

#[test]
fn photos_and_value_totals() {
    let t = Temp::new("photos");
    let mut c = Collection::create(&t.0, "H0").unwrap();
    let a = c.add_item(&car("Coach", 280.0), None).unwrap();
    assert!(
        c.add_photo(PhotoOwner::Item(&a.id), b"not a picture", None, None)
            .is_err()
    );
    let p1 = c
        .add_photo(PhotoOwner::Item(&a.id), PNG, Some("Side"), None)
        .unwrap();
    let p2 = c
        .add_photo(
            PhotoOwner::Item(&a.id),
            PNG,
            None,
            Some("https://example.com/a.png"),
        )
        .unwrap();
    assert_eq!((p1.position, p2.position), (0, 1));
    c.update_photo(&p2.id, None, true).unwrap();
    let photos = c.item(&a.id).unwrap().photos;
    assert_eq!(photos[0].id, p2.id, "now the main picture");
    assert_eq!(c.photo_data(&p1.id).unwrap().0, "image/png");

    for (name, status, price, value) in [
        ("A", Status::Owned, 100.0, Some(150.0)),
        ("B", Status::Owned, 50.0, None),
        ("C", Status::Wishlist, 500.0, None),
    ] {
        c.add_item(
            &ItemInput {
                fields: ItemFields {
                    status: Some(status),
                    price: Some(price),
                    estimated_value: value,
                    currency: Some("EUR".into()),
                    ..Default::default()
                },
                ..car(name, 100.0)
            },
            None,
        )
        .unwrap();
    }
    let v = &c.info().unwrap().value[0];
    assert_eq!(
        (v.paid, v.estimated, v.counted),
        (150.0, 200.0, 2),
        "wish list not counted"
    );
}

#[test]
fn other_programs_see_changes() {
    let t = Temp::new("shared");
    let mut a = Collection::create(&t.0, "H0").unwrap();
    let mut b = Collection::open(&t.0).unwrap();
    assert!(!b.poll());
    a.add_item(&loco("New"), None).unwrap();
    assert!(b.poll(), "b notices a's change");
    assert_eq!(b.list_items(&ItemFilter::default()).unwrap().len(), 1);
}

#[test]
fn json_is_plain() {
    let item = ItemInput {
        fields: ItemFields {
            current: Some(Current::Ac3Rail),
            ..Default::default()
        },
        ..loco("X")
    };
    let json = serde_json::to_value(&item).unwrap();
    assert_eq!(json["kind"], "locomotive");
    assert_eq!(json["current"], "ac_3rail");
    let back: ItemInput = serde_json::from_value(serde_json::json!({
        "name": "Y", "kind": "car", "length_mm": 280, "epochs": ["III", "IV"]
    }))
    .unwrap();
    assert_eq!(back.fields.length_mm, Some(280.0));
}

/// A collection made by the first version: signals and decoders weren't
/// kinds yet, and Motorola addresses stopped at 255.
fn version_1_file(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(include_str!("schema_v1.sql")).unwrap();
    conn.pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    conn.execute_batch(
        "INSERT INTO collection (id, name) VALUES ('c', 'Old');
         INSERT INTO item (id, name, kind, length_mm) VALUES ('i1', 'V 200', 'locomotive', 210),
                                                          ('i2', 'Coach', 'car', 240);
         INSERT INTO item_epoch (item_id, epoch) VALUES ('i1', 'III');
         INSERT INTO decoder (id, item_id, purpose, mm_address, protocols) VALUES ('d1', 'i1', 'drive', 21, 'mm2');
         INSERT INTO function (decoder_id, number, label, role) VALUES ('d1', 0, 'Lights', 'headlights');
         INSERT INTO train_set (id, name) VALUES ('s1', 'Local');
         INSERT INTO set_member (set_id, position, item_id) VALUES ('s1', 0, 'i1'), ('s1', 1, 'i2');",
    )
    .unwrap();
}

#[test]
fn a_version_1_collection_is_upgraded_on_open() {
    let t = Temp::new("upgrade");
    version_1_file(&t.0);
    let mut c = Collection::open(&t.0).unwrap();
    let version: i32 = c
        .conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, FORMAT_VERSION);

    // Everything is still there, links included.
    let loco = c.item("i1").unwrap();
    assert_eq!(loco.epochs, ["III"]);
    assert_eq!(loco.decoders[0].fields.mm_address, Some(21));
    assert_eq!(loco.decoders[0].functions[0].role, FunctionRole::Headlights);
    assert_eq!(c.set("s1").unwrap().length_mm, 450.0);
    let overview: i64 = c
        .conn
        .query_row("SELECT count(*) FROM item_overview", [], |r| r.get(0))
        .unwrap();
    assert_eq!(overview, 2);

    // The new kinds and accessory addresses work.
    let signal = ItemInput {
        name: Some("Home signal".into()),
        kind: Some(ItemKind::Signal),
        ..Default::default()
    };
    let accessory = DecoderInput {
        fields: DecoderFields {
            mm_address: Some(300),
            ..Default::default()
        },
        ..Default::default()
    };
    let s = c.add_item(&signal, Some(&accessory)).unwrap();
    assert_eq!(s.decoders[0].fields.purpose, Some(DecoderPurpose::Accessory));
    let spare = ItemInput {
        name: Some("Spare LokPilot".into()),
        kind: Some(ItemKind::Decoder),
        ..Default::default()
    };
    c.add_item(&spare, None).unwrap();

    // A locomotive still stops at 255 for Motorola.
    let too_high = DecoderInput {
        fields: DecoderFields {
            mm_address: Some(300),
            ..Default::default()
        },
        ..Default::default()
    };
    let err = c.add_decoder("i1", &too_high).unwrap_err().to_string();
    assert!(err.contains("accessory"), "{err}");

    // Deleting still removes what belongs to an item.
    c.delete_items(&["i1".to_owned()]).unwrap();
    let decoders: i64 = c
        .conn
        .query_row("SELECT count(*) FROM decoder WHERE item_id = 'i1'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(decoders, 0);
    drop(c);

    // Opening again doesn't upgrade twice.
    Collection::open(&t.0).unwrap();
}
