//! An MCP client builds track through the server, over the real protocol.

use railcraft_mcp::{RailCraftServer, railcraft_document::Document};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, CallToolResult},
};
use serde_json::{Value, json};

type Client = rmcp::service::RunningService<rmcp::RoleClient, ()>;

async fn connect(doc: railcraft_mcp::railcraft_document::SharedDocument) -> Client {
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = RailCraftServer::new(doc, None);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server starts");
        running.waiting().await.ok();
    });
    ().serve(client_io).await.expect("client connects")
}

async fn call(client: &Client, tool: &'static str, args: Value) -> CallToolResult {
    let args = match args {
        Value::Object(map) => map,
        _ => panic!("arguments must be an object"),
    };
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
        .await
        .expect("call succeeds at protocol level")
}

fn text(result: &CallToolResult) -> String {
    format!("{:?}", result.content)
}

fn structured(result: &CallToolResult) -> &Value {
    assert_ne!(result.is_error, Some(true), "tool failed: {result:?}");
    result.structured_content.as_ref().expect("structured result")
}

#[tokio::test]
async fn agent_builds_a_siding() {
    let doc = Document::new().shared();
    let client = connect(doc.clone()).await;

    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    for expected in [
        "list_track_systems",
        "list_pieces",
        "get_layout",
        "parts_list",
        "add_piece",
        "flip_piece",
        "delete_pieces",
        "set_piece_heights",
        "set_height_rules",
        "create_layer",
        "update_layer",
        "delete_layer",
        "move_layer",
        "move_pieces_to_layer",
        "create_block",
        "update_block",
        "delete_block",
        "set_pieces_block",
        "set_track_support",
        "set_switch_control",
        "start_operating",
        "stop_operating",
        "get_operation",
        "set_power",
        "emergency_stop",
        "set_switch",
        "drive",
        "set_function",
        "place_train",
        "remove_train",
        "send_train",
        "create_area",
        "update_area",
        "delete_area",
        "update_switch",
        "group_switches",
        "name_switches",
        "add_shape",
        "update_shape",
        "delete_shapes",
        "plan_connection",
        "connect_ends",
        "get_benchwork",
        "set_benchwork",
        "create_module",
        "update_module",
        "delete_module",
        "modules_from_generated",
        "add_leg",
        "move_leg",
        "remove_leg",
        "build_by_hand",
        "generate_again",
        "add_board",
        "update_board",
        "delete_board",
        "export_model",
        "set_command_station",
        "test_command_station",
        "find_command_stations",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}: {names:?}");
    }

    let systems = call(&client, "list_track_systems", json!({})).await;
    assert!(structured(&systems)["systems"].to_string().contains("marklin-c"));

    let turnouts = call(
        &client,
        "list_pieces",
        json!({"system": "marklin-c", "category": "turnout"}),
    )
    .await;
    assert!(structured(&turnouts)["pieces"].to_string().contains("24611"));

    // Turnout, a straight on the main route, a counter-curve on the branch.
    let t = call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24611"}),
    )
    .await;
    let t_id = structured(&t)["id"].as_u64().unwrap();
    call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24188", "attach_to": {"piece": t_id, "connector": 1}}),
    )
    .await;
    let curve = call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24224",
               "attach_to": {"piece": t_id, "connector": 2}, "attach_by": 1}),
    )
    .await;
    let far_end = &structured(&curve)["connectors"][0];
    assert!((far_end["y"].as_f64().unwrap() - 77.5).abs() < 0.2, "{far_end}");

    let layout = call(&client, "get_layout", json!({})).await;
    assert_eq!(structured(&layout)["pieces"].as_array().unwrap().len(), 3);
    assert_eq!(structured(&layout)["open_ends"].as_array().unwrap().len(), 3);

    // The shared document (what the GUI draws) sees the same layout.
    assert_eq!(doc.lock().unwrap().layout().pieces.len(), 3);

    // The turnout gets its decoder address; a straight can't have one.
    let r = call(
        &client,
        "set_switch_control",
        json!({"piece": t_id, "addresses": [12], "inverted": true}),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let layout = call(&client, "get_layout", json!({})).await;
    let pieces = structured(&layout)["pieces"].as_array().unwrap().clone();
    let turnout = pieces.iter().find(|p| p["id"] == json!(t_id)).unwrap();
    assert_eq!(turnout["switch"]["positions"], json!(["straight", "diverging"]));
    assert_eq!(turnout["switch"]["control"]["addresses"], json!([12]));
    assert_eq!(turnout["switch"]["control"]["protocol"], json!("mm"));
    assert_eq!(turnout["switch"]["control"]["switch_time_ms"], json!(200));
    let straight = pieces.iter().find(|p| p["id"] != json!(t_id)).unwrap();
    assert!(straight.get("switch").is_none());
    let bad = call(
        &client,
        "set_switch_control",
        json!({"piece": t_id, "addresses": [400]}),
    )
    .await;
    assert_eq!(bad.is_error, Some(true));
    assert!(text(&bad).contains("1–320"), "{}", text(&bad));
    let bad = call(
        &client,
        "set_switch_control",
        json!({"piece": straight["id"], "addresses": [3]}),
    )
    .await;
    assert!(text(&bad).contains("doesn't switch"), "{}", text(&bad));

    client.cancel().await.ok();
}

/// Poll get_operation until `ok` holds.
async fn wait_for(client: &Client, what: &str, ok: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let r = call(client, "get_operation", json!({})).await;
        let v = structured(&r).clone();
        if ok(&v) {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_groups_and_names_turnouts() {
    let client = connect(Document::new().shared()).await;
    // A turnout with a track on each branch; each track is a block.
    let t = call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24611"}),
    )
    .await;
    let t = structured(&t)["id"].as_u64().unwrap();
    let mut blocks = Vec::new();
    for (i, connector) in [1, 2].into_iter().enumerate() {
        let r = call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188", "attach_to": {"piece": t, "connector": connector}}),
        )
        .await;
        let p = structured(&r)["id"].as_u64().unwrap();
        let name = format!("Yard track {}", i + 1);
        call(&client, "create_block", json!({"name": name, "pieces": [p]})).await;
        blocks.push(p);
    }
    call(
        &client,
        "set_switch_control",
        json!({"piece": t, "addresses": [5]}),
    )
    .await;

    // Worked out from the track: one area, named after its tracks.
    let r = call(&client, "group_switches", json!({})).await;
    let area = &structured(&r)["areas"][0];
    assert_eq!(area["name"], json!("Yard"), "{area}");
    assert_eq!(area["code"], json!("YAR"));
    assert_eq!(area["switches"], json!([t]));
    let area_id = area["id"].as_u64().unwrap();
    let r = call(&client, "update_area", json!({"area": area_id, "code": "Y"})).await;
    assert_eq!(structured(&r)["code"], json!("Y"));

    // Blocks belong to an area too.
    let layout = structured(&call(&client, "get_layout", json!({})).await).clone();
    let yard1 = layout["blocks"][0]["id"].as_u64().unwrap();
    let r = call(&client, "update_block", json!({"block": yard1, "area": area_id})).await;
    assert_eq!(structured(&r)["area"], json!(area_id), "{}", text(&r));
    let r = call(&client, "update_block", json!({"block": yard1, "area": 999})).await;
    assert!(text(&r).contains("999"), "{}", text(&r));
    let layout = structured(&call(&client, "get_layout", json!({})).await).clone();
    assert_eq!(layout["areas"][0]["blocks"], json!([yard1]));

    let r = call(&client, "name_switches", json!({})).await;
    assert_eq!(structured(&r)["named"], json!([{"piece": t, "name": "Y-1"}]));
    let layout = structured(&call(&client, "get_layout", json!({})).await).clone();
    let piece = layout["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(t))
        .unwrap();
    assert_eq!(piece["switch"]["name"], json!("Y-1"));
    assert_eq!(piece["switch"]["area"], json!(area_id));

    // By hand; names are unique.
    let r = call(
        &client,
        "update_switch",
        json!({"piece": t, "name": "Yard entry"}),
    )
    .await;
    assert_eq!(structured(&r)["switch"]["name"], json!("Yard entry"));
    let r = call(&client, "update_switch", json!({"piece": blocks[0], "name": "X"})).await;
    assert!(text(&r).contains("only turnouts and slips"), "{}", text(&r));

    // Operating: set it by name; the log uses the name.
    call(&client, "start_operating", json!({})).await;
    wait_for(&client, "connection", |v| v["connected_to"] == json!("Simulator")).await;
    call(&client, "set_power", json!({"on": true})).await;
    wait_for(&client, "power", |v| v["power"] == json!("on")).await;
    let r = call(
        &client,
        "set_switch",
        json!({"piece": "yard entry", "position": "diverging"}),
    )
    .await;
    assert!(
        text(&r).contains("Switching Yard entry to diverging."),
        "{}",
        text(&r)
    );
    let op = wait_for(&client, "turnout", |v| {
        v["switches"][0]["position"] == json!("diverging")
    })
    .await;
    assert_eq!(op["switches"][0]["area"], json!("Yard"));
    let block = op["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == json!(yard1))
        .unwrap();
    assert_eq!(block["area"], json!("Yard"), "{block}");
    let r = call(
        &client,
        "set_switch",
        json!({"piece": "nope", "position": "straight"}),
    )
    .await;
    assert!(text(&r).contains("Yard entry"), "{}", text(&r));

    call(&client, "delete_area", json!({"area": area_id})).await;
    let layout = structured(&call(&client, "get_layout", json!({})).await).clone();
    assert_eq!(layout["areas"], json!([]));
    assert_eq!(layout["blocks"][0].get("area"), None);
    client.cancel().await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_places_a_train_and_sends_it_somewhere() {
    let client = connect(Document::new().shared()).await;
    // Six straight pieces in a row: blocks "West" and "East".
    let mut pieces = Vec::new();
    for i in 0..6 {
        let args = match pieces.last() {
            None => json!({"system": "marklin-c", "article": "24188"}),
            Some(&prev) => json!({"system": "marklin-c", "article": "24188",
                                  "attach_to": {"piece": prev, "connector": 1}}),
        };
        let r = call(&client, "add_piece", args).await;
        assert_ne!(r.is_error, Some(true), "piece {i}: {r:?}");
        pieces.push(structured(&r)["id"].as_u64().unwrap());
    }
    let west = call(
        &client,
        "create_block",
        json!({"name": "West", "pieces": &pieces[..3]}),
    )
    .await;
    let west = structured(&west)["id"].as_u64().unwrap();
    let east = call(
        &client,
        "create_block",
        json!({"name": "East", "pieces": &pieces[3..]}),
    )
    .await;
    let east = structured(&east)["id"].as_u64().unwrap();

    call(&client, "start_operating", json!({})).await;
    wait_for(&client, "connection", |v| v["connected_to"] == json!("Simulator")).await;
    call(&client, "set_power", json!({"on": true})).await;
    wait_for(&client, "power", |v| v["power"] == json!("on")).await;

    // Wrong block: refused with the blocks there are.
    let r = call(&client, "place_train", json!({"train": "MM 21", "block": "Yard"})).await;
    assert!(
        text(&r).contains("West (") && text(&r).contains("East ("),
        "{}",
        text(&r)
    );

    let r = call(
        &client,
        "place_train",
        json!({"train": "MM 21", "block": "West", "facing": "East"}),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let op = wait_for(&client, "occupied", |v| v["blocks"][0]["occupied"] == json!(true)).await;
    assert_eq!(op["trains"][0]["block"], json!(west));
    assert_eq!(op["blocks"][0]["train"], json!("MM 21"));

    // Behind it is the end of the track.
    let r = call(
        &client,
        "send_train",
        json!({"train": "MM 21", "destination": "West"}),
    )
    .await;
    assert!(text(&r).contains("already in West"), "{}", text(&r));

    let r = call(
        &client,
        "send_train",
        json!({"train": "MM 21", "destination": "East", "speed_percent": 100}),
    )
    .await;
    assert!(text(&r).contains("goes to East"), "{}", text(&r));
    let op = wait_for_long(&client, "arrival", |v| {
        v["trains"][0]["block"] == json!(east) && v["trains"][0]["destination"].is_null()
    })
    .await;
    assert_eq!(op["trains"][0]["speed"], json!(0));
    let log: Vec<String> = op["log"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["text"].as_str().unwrap().to_owned())
        .collect();
    assert!(log.iter().any(|l| l == "MM 21 has arrived in East."), "{log:?}");
    // The simulator agrees: the train left West.
    wait_for(&client, "west free", |v| {
        v["blocks"][0]["occupied"] == json!(false)
    })
    .await;

    let r = call(&client, "remove_train", json!({"train": "MM 21"})).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let op = structured(&call(&client, "get_operation", json!({})).await).clone();
    assert_eq!(op["trains"], json!([]));
    client.cancel().await.ok();
}

/// Like `wait_for`, for things that take seconds (a train running).
async fn wait_for_long(client: &Client, what: &str, ok: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        let r = call(client, "get_operation", json!({})).await;
        let v = structured(&r).clone();
        if ok(&v) {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let r = call(client, "get_operation", json!({})).await;
    panic!("timed out waiting for {what}: {:#}", structured(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_operates_the_layout() {
    let client = connect(Document::new().shared()).await;
    let t = call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24611"}),
    )
    .await;
    let t_id = structured(&t)["id"].as_u64().unwrap();
    call(
        &client,
        "set_switch_control",
        json!({"piece": t_id, "addresses": [1]}),
    )
    .await;

    // Nothing runs before operating starts.
    let r = call(&client, "drive", json!({"loco": "MM 21", "speed_percent": 40})).await;
    assert_eq!(r.is_error, Some(true));
    assert!(text(&r).contains("start operating"), "{}", text(&r));

    let r = call(&client, "start_operating", json!({"station": "simulator"})).await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let op = wait_for(&client, "connection", |v| v["connected_to"] == json!("Simulator")).await;
    assert_eq!(op["switches"][0]["piece"], json!(t_id));
    assert_eq!(op["switches"][0]["has_decoder"], json!(true));

    // Power is not on yet: refused, with the reason.
    let r = call(&client, "drive", json!({"loco": "MM 21", "speed_percent": 40})).await;
    assert!(text(&r).contains("power is off"), "{}", text(&r));

    call(&client, "set_power", json!({"on": true})).await;
    wait_for(&client, "power", |v| v["power"] == json!("on")).await;
    let r = call(
        &client,
        "drive",
        json!({"loco": "MM 21", "speed_percent": 40, "direction": "forward"}),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    call(
        &client,
        "set_function",
        json!({"loco": "MM 21", "function": "F0", "on": true}),
    )
    .await;
    let op = structured(&call(&client, "get_operation", json!({})).await).clone();
    let loco = &op["locos"][0];
    assert_eq!(loco["name"], json!("MM 21"));
    assert_eq!(loco["speed_percent"], json!(40.0));
    assert_eq!(loco["functions"][0]["number"], json!(0));
    assert_eq!(loco["functions"][0]["on"], json!(true));

    let r = call(
        &client,
        "set_switch",
        json!({"piece": t_id, "position": "diverging"}),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let op = wait_for(&client, "turnout", |v| {
        v["switches"][0]["position"] == json!("diverging")
    })
    .await;
    let seq = op["log"].as_array().unwrap().last().unwrap()["seq"]
        .as_u64()
        .unwrap();
    let bad = call(&client, "set_switch", json!({"piece": t_id, "position": "left"})).await;
    assert!(text(&bad).contains("straight, diverging"), "{}", text(&bad));

    // Emergency stop: power off, the loco stands.
    call(&client, "emergency_stop", json!({})).await;
    let op = wait_for(&client, "stop", |v| v["power"] == json!("off")).await;
    assert_eq!(op["locos"][0]["speed_percent"], json!(0.0));
    let newer = structured(&call(&client, "get_operation", json!({"log_since": seq})).await).clone();
    assert!(
        newer["log"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["seq"].as_u64().unwrap() > seq)
    );
    assert!(newer["log"].to_string().contains("Emergency stop"));

    call(&client, "stop_operating", json!({})).await;
    let op = structured(&call(&client, "get_operation", json!({})).await).clone();
    assert_eq!(op["operating"], json!(false));
    client.cancel().await.ok();
}

#[tokio::test]
async fn errors_come_back_as_tool_errors_with_guidance() {
    let client = connect(Document::new().shared()).await;
    call(
        &client,
        "add_piece",
        json!({"system": "marklin-k", "article": "2200"}),
    )
    .await;
    let second = call(
        &client,
        "add_piece",
        json!({"system": "marklin-k", "article": "2200"}),
    )
    .await;
    assert_eq!(second.is_error, Some(true));
    let text = format!("{:?}", second.content);
    assert!(text.contains("attach_to"), "{text}");

    let missing = call(&client, "delete_pieces", json!({"pieces": [99]})).await;
    assert_eq!(missing.is_error, Some(true));
    client.cancel().await.ok();
}

#[tokio::test]
async fn agent_uses_layers_blocks_heights_and_shapes() {
    let doc = Document::new().shared();
    let client = connect(doc.clone()).await;

    // Four straights in a row.
    let mut ids = vec![];
    let first = call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24188"}),
    )
    .await;
    ids.push(structured(&first)["id"].as_u64().unwrap());
    for _ in 0..3 {
        let last = *ids.last().unwrap();
        let p = call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188", "attach_to": {"piece": last, "connector": 1}}),
        )
        .await;
        ids.push(structured(&p)["id"].as_u64().unwrap());
    }

    // A block over the middle two pieces.
    let block = call(
        &client,
        "create_block",
        json!({"name": "Platform", "pieces": [ids[1], ids[2]]}),
    )
    .await;
    assert_eq!(structured(&block)["pieces"], json!([ids[1], ids[2]]));

    // Raise the last piece: the run ramps up to it.
    call(&client, "set_height_rules", json!({"max_grade_percent": 5})).await;
    call(
        &client,
        "set_piece_heights",
        json!({"pieces": [ids[0]], "height_mm": 0}),
    )
    .await;
    let raised = call(
        &client,
        "set_piece_heights",
        json!({"pieces": [ids[3]], "height_mm": 15}),
    )
    .await;
    assert_eq!(structured(&raised)["pieces"][0]["height_mm"], json!(15.0));
    let layout = call(&client, "get_layout", json!({})).await;
    let mid = &structured(&layout)["pieces"][2]["connectors"][0]["z"];
    assert!((mid.as_f64().unwrap() - 7.5).abs() < 0.01, "{mid}");

    // A baseboard on the benchwork layer, and a scenery layer with a label.
    let board = call(
        &client,
        "add_shape",
        json!({"geometry": {"kind": "rect", "x1": -100, "y1": -300, "x2": 900, "y2": 300}, "fill": "#c8a878"}),
    )
    .await;
    assert_eq!(structured(&board)["fill"], json!("#c8a878"));
    let scenery = call(
        &client,
        "create_layer",
        json!({"name": "Labels", "kind": "above"}),
    )
    .await;
    let label_layer = structured(&scenery)["id"].as_u64().unwrap();
    let label = call(
        &client,
        "add_shape",
        json!({"layer": label_layer, "geometry": {"kind": "text", "x": 200, "y": 100, "text": "Station"}}),
    )
    .await;
    assert_eq!(structured(&label)["layer"], json!(label_layer));

    // Lock the track layer: edits are refused with an explanation.
    let track = structured(&layout)["pieces"][0]["layer"].as_u64().unwrap();
    call(&client, "update_layer", json!({"layer": track, "locked": true})).await;
    let refused = call(&client, "delete_pieces", json!({"pieces": [ids[0]]})).await;
    assert_eq!(refused.is_error, Some(true));
    assert!(format!("{:?}", refused.content).contains("locked"));
    call(&client, "update_layer", json!({"layer": track, "locked": false})).await;

    // Deleting the last piece frees the previous one's end.
    let deleted = call(&client, "delete_pieces", json!({"pieces": [ids[3]]})).await;
    assert_eq!(
        structured(&deleted)["freed_ends"],
        json!([{"piece": ids[2], "connector": 1}])
    );

    let parts = call(&client, "parts_list", json!({})).await;
    assert_eq!(structured(&parts)["total_pieces"], json!(3));

    client.cancel().await.ok();
}

#[tokio::test]
async fn agent_joins_two_ends_automatically() {
    let doc = Document::new().shared();
    let client = connect(doc.clone()).await;
    let place = |x: f64, y: f64| json!({"system": "marklin-c", "article": "24188", "position": {"x": x, "y": y, "rotation_deg": 0}});
    let a = call(&client, "add_piece", place(0.0, 0.0)).await;
    let b = call(&client, "add_piece", place(900.0, 77.5)).await;
    let (a, b) = (
        structured(&a)["id"].as_u64().unwrap(),
        structured(&b)["id"].as_u64().unwrap(),
    );
    let ends = json!({"from": {"piece": a, "connector": 1}, "to": {"piece": b, "connector": 0}});

    let plan = call(&client, "plan_connection", ends.clone()).await;
    let pieces = structured(&plan)["pieces"].as_array().unwrap().len();
    assert!(pieces > 0);
    assert!(structured(&plan)["gap_mm"].as_f64().unwrap() <= 1.0);

    let laid = call(&client, "connect_ends", ends).await;
    assert_eq!(structured(&laid)["joined"], json!(true));
    assert_eq!(structured(&laid)["pieces"].as_array().unwrap().len(), pieces);

    // Joining an end that is no longer open is refused with guidance.
    let again = call(
        &client,
        "connect_ends",
        json!({"from": {"piece": a, "connector": 1}, "to": {"piece": b, "connector": 0}}),
    )
    .await;
    assert_eq!(again.is_error, Some(true));
    assert!(format!("{:?}", again.content).contains("open_ends"));
    client.cancel().await.ok();
}

#[tokio::test]
async fn agent_generates_benchwork() {
    let doc = Document::new().shared();
    let client = connect(doc.clone()).await;
    let mut last = structured(
        &call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188"}),
        )
        .await,
    )["id"]
        .as_u64()
        .unwrap();
    let first = last;
    for _ in 0..7 {
        let r = call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188", "attach_to": {"piece": last, "connector": 1}}),
        )
        .await;
        last = structured(&r)["id"].as_u64().unwrap();
    }
    let on = call(
        &client,
        "set_benchwork",
        json!({"enabled": true, "style": "open_grid", "grid_drop": 120}),
    )
    .await;
    let on = structured(&on);
    assert_eq!(on["settings"]["style"], json!("open_grid"));
    assert_eq!(on["modules"].as_array().unwrap().len(), 2);
    assert!(
        on["cut_list"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["kind"] == json!("riser"))
    );

    let full = call(&client, "get_benchwork", json!({"include_parts": true})).await;
    let full = structured(&full);
    assert_eq!(
        full["parts"].as_array().unwrap().len() as u64,
        full["part_count"].as_u64().unwrap()
    );

    // The benchwork is on its own layers, which can't be drawn on.
    let layout = call(&client, "get_layout", json!({})).await;
    let layers = structured(&layout)["layers"].as_array().unwrap().clone();
    let roadbed = layers
        .iter()
        .find(|l| l["generated"] == json!("roadbed"))
        .expect("a roadbed layer");
    assert!(roadbed["items"].as_u64().unwrap() > 0);
    assert!(
        !layers.iter().any(|l| l["generated"] == json!("top")),
        "no table top on an open grid"
    );
    let drawn = call(
        &client,
        "add_shape",
        json!({"layer": roadbed["id"], "geometry": {"kind": "rect", "x1": 0, "y1": 0, "x2": 10, "y2": 10}}),
    )
    .await;
    assert_eq!(drawn.is_error, Some(true));
    assert!(format!("{:?}", drawn.content).contains("generated"));

    // The model, as a file another program can open.
    let dir = std::env::temp_dir().join(format!("railcraft-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("layout.glb");
    let model = call(
        &client,
        "export_model",
        json!({"path": path.display().to_string(), "groups": ["frame", "roadbed", "track"]}),
    )
    .await;
    let model = structured(&model);
    assert_eq!(model["format"], json!("glb"));
    assert_eq!(model["groups"], json!(["frame", "roadbed", "track"]));
    assert!(std::fs::read(&path).unwrap().starts_with(b"glTF"));
    std::fs::remove_dir_all(&dir).ok();

    // A narrower roadbed uses less plywood; 0 goes back to automatic.
    let wide = structured(&call(&client, "get_benchwork", json!({})).await)["plywood_m2"]
        .as_f64()
        .unwrap();
    let narrow = call(
        &client,
        "set_benchwork",
        json!({"roadbed_width": 50, "trackbed_width": 40, "grid_drop": 80}),
    )
    .await;
    let narrow = structured(&narrow);
    assert_eq!(narrow["settings"]["roadbed_width"], json!(50.0));
    assert_eq!(narrow["settings"]["grid_drop"], json!(80.0));
    assert!(narrow["plywood_m2"].as_f64().unwrap() < wide);
    let auto = call(&client, "set_benchwork", json!({"roadbed_width": 0})).await;
    assert_eq!(structured(&auto)["settings"]["roadbed_width"], json!(null));

    // A piece on a bridge gets no roadbed or risers.
    let r = call(
        &client,
        "set_track_support",
        json!({"pieces": [first], "support": "none"}),
    )
    .await;
    assert_ne!(r.is_error, Some(true), "{r:?}");
    let layout = call(&client, "get_layout", json!({})).await;
    let pieces = structured(&layout)["pieces"].as_array().unwrap().clone();
    let piece = pieces.iter().find(|p| p["id"] == json!(first)).unwrap();
    assert_eq!(piece["support"], json!("none"));
    let full = call(&client, "get_benchwork", json!({"include_parts": true})).await;
    let parts = structured(&full)["parts"].as_array().unwrap().clone();
    assert!(
        !parts
            .iter()
            .any(|p| p["pieces"].as_array().unwrap().contains(&json!(first))),
        "nothing under the bridge piece"
    );

    let bad = call(&client, "set_benchwork", json!({"max_module_width": 5000})).await;
    assert_eq!(bad.is_error, Some(true));
    client.cancel().await.ok();
}

#[tokio::test]
async fn agent_draws_benchwork_modules() {
    let doc = Document::new().shared();
    let client = connect(doc.clone()).await;
    // 8 straights along x: 0 to 1506.4 mm.
    let mut last = structured(
        &call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188"}),
        )
        .await,
    )["id"]
        .as_u64()
        .unwrap();
    for _ in 0..7 {
        let r = call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188", "attach_to": {"piece": last, "connector": 1}}),
        )
        .await;
        last = structured(&r)["id"].as_u64().unwrap();
    }
    let error = |r: &CallToolResult| {
        assert_eq!(r.is_error, Some(true), "{r:?}");
        format!("{:?}", r.content)
    };

    // Two modules, the joint at x = 800 (say, to fit the car).
    let station = call(
        &client,
        "create_module",
        json!({"name": "Station", "x1": -100, "y1": -150, "x2": 800, "y2": 150}),
    )
    .await;
    let station = structured(&station).clone();
    let station_id = station["id"].as_u64().unwrap();
    assert_eq!(station["legs"].as_array().unwrap().len(), 4, "{station}");
    let r = call(
        &client,
        "create_module",
        json!({"name": "station", "x1": 800, "y1": -150, "x2": 1610, "y2": 150}),
    )
    .await;
    assert!(error(&r).contains("already a module called station"));
    let r = call(
        &client,
        "create_module",
        json!({"x1": 800, "y1": -150, "x2": 850, "y2": 150}),
    )
    .await;
    assert!(error(&r).contains("at least"));
    let line = call(
        &client,
        "create_module",
        json!({"x1": 800, "y1": -150, "x2": 1610, "y2": 150}),
    )
    .await;
    let line = structured(&line).clone();
    assert_eq!(line["name"], json!("Module 2"));
    let line_id = line["id"].as_u64().unwrap();

    let bench = structured(&call(&client, "get_benchwork", json!({})).await).clone();
    assert_eq!(
        bench["settings"]["enabled"],
        json!(true),
        "drawing a module switches it on"
    );
    let names: Vec<&str> = bench["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Station", "Module 2"], "nothing left to generate");
    assert_eq!(bench["warnings"], json!([]));

    // Lowered by 100 mm: the track on it gets roadbed on risers.
    let r = call(
        &client,
        "update_module",
        json!({"module": line_id, "name": "Line", "top_height": 900}),
    )
    .await;
    let r = structured(&r).clone();
    assert_eq!(
        (
            r["name"].clone(),
            r["top_height"].clone(),
            r["own_height"].clone()
        ),
        (json!("Line"), json!(900.0), json!(true))
    );
    let bench = structured(&call(&client, "get_benchwork", json!({})).await).clone();
    let kinds: Vec<&str> = bench["cut_list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"riser") && kinds.contains(&"roadbed"),
        "{kinds:?}"
    );

    // Legs: move one away from a radiator, leave one out, add one.
    let moved = call(
        &client,
        "move_leg",
        json!({"module": station_id, "leg": 0, "x": 200, "y": -100}),
    )
    .await;
    let moved = structured(&moved).clone();
    assert_eq!(moved["legs_by_hand"], json!(true));
    assert_eq!(moved["legs"][0], json!([200.0, -100.0]));
    assert_eq!(moved["legs"].as_array().unwrap().len(), 4);
    let r = call(&client, "remove_leg", json!({"module": station_id, "leg": 3})).await;
    assert_eq!(structured(&r)["legs"].as_array().unwrap().len(), 3);
    let r = call(&client, "remove_leg", json!({"module": station_id, "leg": 9})).await;
    assert!(error(&r).contains("has no leg 9"));
    let r = call(
        &client,
        "add_leg",
        json!({"module": station_id, "x": 2000, "y": 0}),
    )
    .await;
    assert_eq!(structured(&r)["legs"].as_array().unwrap().len(), 4);
    let bench = structured(&call(&client, "get_benchwork", json!({})).await).clone();
    assert!(
        bench["warnings"]
            .to_string()
            .contains("a leg of Station is outside the module"),
        "{}",
        bench["warnings"]
    );
    let r = call(
        &client,
        "update_module",
        json!({"module": station_id, "auto_legs": true}),
    )
    .await;
    assert_eq!(structured(&r)["legs_by_hand"], json!(false));

    // Without the Line module and without filling in, its track is flagged.
    call(&client, "delete_module", json!({"module": line_id})).await;
    call(&client, "set_benchwork", json!({"fill_rest": false})).await;
    let bench = structured(&call(&client, "get_benchwork", json!({})).await).clone();
    assert!(
        bench["warnings"].to_string().contains("off the benchwork"),
        "{}",
        bench["warnings"]
    );
    // Filled in again, and the generated modules taken over as drawn ones.
    call(&client, "set_benchwork", json!({"fill_rest": true})).await;
    let bench = structured(&call(&client, "get_benchwork", json!({})).await).clone();
    let generated = bench["modules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m.get("id").is_none())
        .count();
    assert!(generated >= 1, "{}", bench["modules"]);
    let r = call(&client, "modules_from_generated", json!({})).await;
    assert_eq!(structured(&r)["modules"].as_array().unwrap().len(), generated);
    let bench = structured(&call(&client, "get_benchwork", json!({})).await).clone();
    assert!(
        bench["modules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m.get("id").is_some())
    );

    let r = call(&client, "update_module", json!({"module": 999, "name": "x"})).await;
    assert!(error(&r).contains("no module drawn by hand with id 999"));
    client.cancel().await.ok();
}

// --- The train library -------------------------------------------------------------

async fn connect_trains() -> Client {
    let (server_io, client_io) = tokio::io::duplex(256 * 1024);
    let lib = railcraft_mcp::railcraft_roster::Library::new().shared();
    let server = railcraft_mcp::TrainsServer::new(lib, None);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server starts");
        running.waiting().await.ok();
    });
    ().serve(client_io).await.expect("client connects")
}

/// A tiny PNG header: enough to be recognised as a picture.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// Serve a picture and a web page on 127.0.0.1, like a shop's site.
async fn picture_server() -> std::net::SocketAddr {
    let app = axum::Router::new()
        .route("/loco.png", axum::routing::get(|| async { PNG.to_vec() }))
        .route("/page", axum::routing::get(|| async { "<html>a page</html>" }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.ok() });
    addr
}

#[tokio::test]
async fn agent_adds_a_bought_locomotive_with_pictures() {
    let client = connect_trains().await;
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    for expected in [
        "get_collection",
        "create_collection",
        "open_collection",
        "update_collection",
        "list_choices",
        "list_items",
        "get_item",
        "add_item",
        "update_item",
        "delete_items",
        "duplicate_item",
        "add_decoder",
        "update_decoder",
        "delete_decoder",
        "update_driving",
        "set_speed_profile",
        "add_maintenance",
        "delete_maintenance",
        "list_sets",
        "get_set",
        "add_set",
        "update_set",
        "delete_sets",
        "add_photo",
        "update_photo",
        "delete_photo",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}: {names:?}");
    }

    // Nothing open yet: the error says what to do.
    let none = call(&client, "get_collection", json!({})).await;
    assert_eq!(none.is_error, Some(true));
    assert!(format!("{:?}", none.content).contains("create_collection"));

    let dir = std::env::temp_dir().join(format!("railcraft-trains-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let info = call(
        &client,
        "create_collection",
        json!({"path": dir.join("h0").display().to_string(), "name": "H0"}),
    )
    .await;
    assert!(structured(&info)["path"].as_str().unwrap().ends_with("h0.sqlite"));

    // "I just bought this one; the DCC address is 212."
    let loco = call(
        &client,
        "add_item",
        json!({
            "name": "BR 218 434-1", "kind": "locomotive", "category": "diesel",
            "manufacturer": "Märklin", "article_number": "39xxx", "operator": "DB",
            "class": "BR 218", "road_number": "218 434-1", "epochs": ["IV", "V"],
            "scale": "H0", "current": "ac_3rail", "length_mm": 188, "prototype_max_speed_kmh": 140,
            "decoder": {
                "dcc_address": 212, "protocols": ["dcc", "mm2", "mfx"],
                "functions": [
                    {"number": 0, "label": "Lights", "role": "headlights"},
                    {"number": 2, "label": "Horn", "role": "horn", "behaviour": "momentary"}
                ]
            }
        }),
    )
    .await;
    let loco = structured(&loco).clone();
    let id = loco["id"].as_str().unwrap().to_owned();
    assert_eq!(loco["epochs"], json!(["IV", "V"]));
    assert_eq!(loco["decoders"][0]["dcc_address"], json!(212));
    assert_eq!(loco["decoders"][0]["functions"][1]["role"], json!("horn"));

    // Pictures from the web, from base64; a web page is refused.
    let web = picture_server().await;
    let photo = call(
        &client,
        "add_photo",
        json!({"item": "BR 218 434-1", "url": format!("http://{web}/loco.png"), "caption": "Side view"}),
    )
    .await;
    let photo = structured(&photo);
    assert_eq!(photo["mime"], json!("image/png"));
    assert!(photo["source"].as_str().unwrap().ends_with("/loco.png"));
    let page = call(
        &client,
        "add_photo",
        json!({"item": id, "url": format!("http://{web}/page")}),
    )
    .await;
    assert_eq!(page.is_error, Some(true));
    assert!(format!("{:?}", page.content).contains("not a picture"));
    let b64 = call(
        &client,
        "add_photo",
        json!({"item": id, "data_base64": "iVBORw0KGgoAAAANSUhEUg=="}),
    )
    .await;
    assert_ne!(b64.is_error, Some(true), "{b64:?}");

    // Coaches, a set, and what it is all worth.
    for (name, price) in [("Coach 1", 60), ("Coach 2", 60)] {
        call(
            &client,
            "add_item",
            json!({"name": name, "kind": "car", "length_mm": 282, "price": price, "currency": "EUR"}),
        )
        .await;
    }
    let set = call(
        &client,
        "add_set",
        json!({"name": "Holiday express", "members": [
            {"item": "BR 218 434-1"}, {"item": "Coach 1"}, {"item": "Coach 2", "reversed": true}
        ]}),
    )
    .await;
    let set = structured(&set);
    assert_eq!(set["length_mm"], json!(752.0));
    assert_eq!(set["powered"], json!(1));
    assert_eq!(set["members"][2]["reversed"], json!(true));

    let found = call(&client, "list_items", json!({"address": 212})).await;
    assert_eq!(structured(&found)["items"].as_array().unwrap().len(), 1);
    let info = call(&client, "get_collection", json!({})).await;
    let info = structured(&info);
    assert_eq!(info["items"], json!(3));
    assert_eq!(info["value"][0]["paid"], json!(120.0));

    let taken = call(&client, "add_item", json!({"name": "coach 1", "kind": "car"})).await;
    assert_eq!(taken.is_error, Some(true));
    assert!(format!("{:?}", taken.content).contains("already used"));

    // Changes keep the id.
    let renamed = call(
        &client,
        "update_item",
        json!({"item": id, "changes": {"name": "218 434", "clear": ["category"]}}),
    )
    .await;
    let renamed = structured(&renamed);
    assert_eq!(renamed["id"], json!(id));
    assert!(renamed.get("category").is_none());

    // Signals and loose decoders are kinds of their own.
    let signal = call(
        &client,
        "add_item",
        json!({"name": "Home signal 7039", "kind": "signal", "category": "light signal",
               "manufacturer": "Märklin", "decoder": {"mm_address": 300}}),
    )
    .await;
    assert_ne!(signal.is_error, Some(true), "{signal:?}");
    assert_eq!(structured(&signal)["decoders"][0]["purpose"], json!("accessory"));
    let spare = call(
        &client,
        "add_item",
        json!({"name": "Spare LokPilot", "kind": "decoder"}),
    )
    .await;
    assert_ne!(spare.is_error, Some(true), "{spare:?}");
    let choices = call(&client, "list_choices", json!({})).await;
    let kinds = structured(&choices)["item_kinds"].to_string();
    assert!(kinds.contains("signal") && kinds.contains("decoder"), "{kinds}");
    client.cancel().await.ok();
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn agent_builds_a_module_board_by_board() {
    let doc = Document::new().shared();
    let client = connect(doc.clone()).await;
    // 8 straights along x: 0 to 1506.4 mm, at height 0 (1000 mm up).
    let mut last = structured(
        &call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188"}),
        )
        .await,
    )["id"]
        .as_u64()
        .unwrap();
    for _ in 0..7 {
        let r = call(
            &client,
            "add_piece",
            json!({"system": "marklin-c", "article": "24188", "attach_to": {"piece": last, "connector": 1}}),
        )
        .await;
        last = structured(&r)["id"].as_u64().unwrap();
    }
    let error = |r: &CallToolResult| {
        assert_eq!(r.is_error, Some(true), "{r:?}");
        format!("{:?}", r.content)
    };
    // One module, lowered 100 mm: a top, frame, legs, roadbed and risers.
    let line = call(
        &client,
        "create_module",
        json!({"name": "Line", "x1": -100, "y1": -150, "x2": 1610, "y2": 150}),
    )
    .await;
    let id = structured(&line)["id"].as_u64().unwrap();
    call(&client, "update_module", json!({"module": id, "top_height": 900})).await;
    let bench = || async { structured(&call(&client, "get_benchwork", json!({})).await).clone() };
    let generated = bench().await;

    let r = call(
        &client,
        "add_board",
        json!({"module": id, "kind": "joist", "x1": 500, "y1": -132, "x2": 500, "y2": 132}),
    )
    .await;
    assert!(error(&r).contains("Line is generated: build_by_hand first"));

    // Build by hand: the same boards, now with ids.
    let built = structured(&call(&client, "build_by_hand", json!({"module": id})).await).clone();
    assert_eq!(built["by_hand"], json!(true));
    let kinds: Vec<&str> = built["boards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["kind"].as_str().unwrap())
        .collect();
    for k in ["top", "side_beam", "end_beam", "joist", "leg", "roadbed", "riser"] {
        assert!(kinds.contains(&k), "{k} in {kinds:?}");
    }
    assert!(!kinds.contains(&"trackbed"));
    assert_eq!(
        bench().await["cut_list"],
        generated["cut_list"],
        "nothing changes yet"
    );
    let r = call(&client, "build_by_hand", json!({"module": id})).await;
    assert!(error(&r).contains("already built by hand"));

    // An extra joist, placed exactly: it sits in the frame (900 - 12 mm plywood).
    let joist = call(
        &client,
        "add_board",
        json!({"module": id, "kind": "joist", "x1": 500, "y1": -132, "x2": 500, "y2": 132}),
    )
    .await;
    let joist = structured(&joist).clone();
    let jid = joist["id"].as_u64().unwrap();
    assert_eq!(
        (
            joist["length"].clone(),
            joist["z_top"].clone(),
            joist["z_bottom"].clone(),
            joist["set"].clone()
        ),
        (json!(264.0), json!(888.0), json!(818.0), json!([]))
    );
    assert_eq!(joist["layer"], json!("frame"));
    // Lower it and make it wider; then let its top follow the frame again.
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "top": 870, "width": 22}),
    )
    .await;
    let r = structured(&r).clone();
    assert_eq!(
        (r["z_top"].clone(), r["width"].clone()),
        (json!(870.0), json!(22.0))
    );
    assert_eq!(r["set"], json!(["width", "top"]));
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "follow": ["top"]}),
    )
    .await;
    assert_eq!(structured(&r)["z_top"], json!(888.0));
    // Length and angle about its first end, then move it along.
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "length": 200, "angle": std::f64::consts::FRAC_PI_2}),
    )
    .await;
    let r = structured(&r).clone();
    assert_eq!((r["x2"].clone(), r["y2"].clone()), (json!(500.0), json!(68.0)));
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "dx": 100}),
    )
    .await;
    assert_eq!(structured(&r)["x1"], json!(600.0));
    let parts = structured(&call(&client, "get_benchwork", json!({"include_parts": true})).await).clone();
    assert!(
        parts["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["board"] == json!(jid) && p["thickness"] == json!(22.0)),
        "the built part knows its board"
    );

    // A riser under the track reaches up to the roadbed under it.
    let riser = call(
        &client,
        "add_board",
        json!({"module": id, "kind": "riser", "x1": 700, "y1": -35, "x2": 700, "y2": 35}),
    )
    .await;
    let riser = structured(&riser).clone();
    assert_eq!(
        (riser["z_bottom"].clone(), riser["z_top"].clone()),
        (json!(900.0), json!(988.0))
    );

    // Moving the module takes its boards along; resizing it doesn't.
    call(
        &client,
        "update_module",
        json!({"module": id, "x1": -90, "x2": 1620}),
    )
    .await;
    let r = call(&client, "update_module", json!({"module": id, "x2": 1650})).await;
    let moved = structured(&r)["boards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["id"] == json!(riser["id"]))
        .unwrap()
        .clone();
    assert_eq!(moved["x1"], json!(710.0));
    call(&client, "update_module", json!({"module": id, "x2": 1620})).await;
    let r = call(
        &client,
        "update_module",
        json!({"module": id, "x1": -100, "x2": 1610}),
    )
    .await;
    let back = structured(&r)["boards"].to_string();
    assert!(back.contains(r#""x1":700.0"#), "moved back with it: {back}");

    // Mistakes are explained.
    let r = call(
        &client,
        "add_board",
        json!({"module": id, "kind": "top", "x1": 0, "y1": 0, "x2": 10, "y2": 0}),
    )
    .await;
    assert!(error(&r).contains("needs an outline"));
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "kind": "top"}),
    )
    .await;
    assert!(error(&r).contains("timber stays timber"));
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "x2": 600, "y2": -132}),
    )
    .await;
    assert!(error(&r).contains("at least 1 mm"));
    let r = call(
        &client,
        "update_board",
        json!({"module": id, "board": jid, "top": 800, "bottom": 850}),
    )
    .await;
    assert!(error(&r).contains("must be above its bottom"));
    let r = call(&client, "delete_board", json!({"module": id, "board": 999})).await;
    assert!(error(&r).contains("has no board 999"));

    // Take the roadbed away: the track has nothing under it.
    let roadbed: Vec<u64> =
        structured(&call(&client, "delete_board", json!({"module": id, "board": jid})).await)["boards"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| b["kind"] == json!("roadbed"))
            .map(|b| b["id"].as_u64().unwrap())
            .collect();
    assert!(!roadbed.is_empty());
    for b in roadbed {
        call(&client, "delete_board", json!({"module": id, "board": b})).await;
    }
    let warnings = bench().await["warnings"].to_string();
    assert!(warnings.contains("in Line has nothing under it"), "{warnings}");

    // Generated again: as at the start.
    let again = structured(&call(&client, "generate_again", json!({"module": id})).await).clone();
    assert_eq!((again.get("by_hand"), again.get("boards")), (None, None));
    assert_eq!(bench().await["cut_list"], generated["cut_list"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_connects_to_a_marklin_gleisbox_and_reads_s88_contacts() {
    use railcraft_protocols::marklin::{FakeGleisbox, frame::cmd};
    use railcraft_protocols::{NetTransport, marklin::Frame};
    let fake = FakeGleisbox::start(NetTransport::Tcp).unwrap();
    let client = connect(Document::new().shared()).await;

    let s = call(
        &client,
        "add_piece",
        json!({"system": "marklin-c", "article": "24188"}),
    )
    .await;
    let piece = structured(&s)["id"].as_u64().unwrap();
    let b = call(
        &client,
        "create_block",
        json!({"name": "Siding", "pieces": [piece]}),
    )
    .await;
    let block = structured(&b)["id"].as_u64().unwrap();
    let b = call(
        &client,
        "update_block",
        json!({"block": block, "feedback": {"module": 2, "contact": 5}}),
    )
    .await;
    assert_eq!(structured(&b)["feedback"], json!({"module": 2, "contact": 5}));
    let b2 = call(&client, "create_block", json!({"name": "Other", "pieces": []})).await;
    if b2.is_error != Some(true) {
        let other = structured(&b2)["id"].as_u64().unwrap();
        let r = call(
            &client,
            "update_block",
            json!({"block": other, "feedback": {"module": 2, "contact": 5}}),
        )
        .await;
        assert!(text(&r).contains("already reports block"), "{}", text(&r));
    }

    // Unset, the station is the SRSEII's usual name.
    let r = call(&client, "set_command_station", json!({})).await;
    assert_eq!(structured(&r)["host"], json!("modellbahn"));
    let host = fake.settings().host;
    let r = call(
        &client,
        "set_command_station",
        json!({"host": host, "transport": "tcp"}),
    )
    .await;
    assert_eq!(structured(&r)["host"], json!(host));

    let r = call(&client, "test_command_station", json!({})).await;
    let kinds: Vec<String> = structured(&r)["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["Gleisbox", "Mobile Station 2"]);

    let r = call(&client, "start_operating", json!({"station": "marklin_can"})).await;
    assert!(text(&r).contains("Connecting to 127.0.0.1"), "{}", text(&r));
    wait_for(&client, "connection", |v| {
        v["connected_to"]
            .as_str()
            .is_some_and(|n| n.starts_with("Märklin CAN"))
    })
    .await;
    call(&client, "set_power", json!({"on": true})).await;
    wait_for(&client, "power on", |v| v["power"] == json!("on")).await;
    assert_eq!(fake.power(), Some(true));

    // Something on the siding where no train is: everything stops.
    fake.report_contact(2, 5, true);
    let op = wait_for(&client, "occupied", |v| v["blocks"][0]["occupied"] == json!(true)).await;
    assert_eq!(
        op["feedback"][0],
        json!({"module": 2, "contact": 5, "occupied": true})
    );
    wait_for(&client, "emergency stop", |v| v["power"] == json!("off")).await;
    for _ in 0..100 {
        if fake.power() == Some(false) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let stops = fake
        .received()
        .into_iter()
        .filter(|f: &Frame| f.command == cmd::SYSTEM && !f.response && f.data[4] == 0)
        .count();
    assert!(stops >= 1, "a stop went to the Gleisbox");
    call(&client, "stop_operating", json!({})).await;
    client.cancel().await.ok();
}
