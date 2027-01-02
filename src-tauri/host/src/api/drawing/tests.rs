use super::*;

fn drawn(nodes: Value, edges: Value, direction: &str) -> Scene {
    let mut scene = Scene::read(&[]);
    let edit = json!({ "add_nodes": nodes, "add_edges": edges, "direction": direction });
    change(&mut scene, edit).unwrap();
    scene
}

fn change(scene: &mut Scene, edit: Value) -> AppResult<()> {
    scene.edit(serde_json::from_value(edit).unwrap())
}

fn again(scene: Scene) -> Scene {
    Scene::read(&scene.write(&[]))
}

fn flow() -> Scene {
    let nodes = json!([
        { "id": "start", "text": "Order comes in", "shape": "ellipse", "color": "green" },
        { "id": "stock", "text": "In stock?", "shape": "diamond" },
        { "id": "ship", "text": "Pack it and ship it to the customer before noon" },
        { "id": "wait", "text": "Wait", "color": "yellow" },
    ]);
    let edges = json!([
        { "from": "start", "to": "stock" },
        { "from": "stock", "to": "ship", "text": "yes" },
        { "from": "stock", "to": "wait", "text": "no" },
        { "from": "wait", "to": "stock", "dashed": true },
        { "from": "wait", "to": "wait", "text": "daily" },
    ]);
    drawn(nodes, edges, "down")
}

/// Boxes that lie over each other, and words that leave their box.
fn faults(scene: &Scene) -> Vec<String> {
    let mut faults = Vec::new();
    let nodes = scene.nodes();
    for (at, one) in nodes.iter().enumerate() {
        let (left, top, right, bottom) = bounds(one);
        for other in &nodes[at + 1..] {
            let it = bounds(other);
            if it.0 < right && it.2 > left && it.1 < bottom && it.3 > top {
                faults.push(format!("{} is over {}", one["id"], other["id"]));
            }
        }
        if let Some(words) = scene.words(text(one, "id")) {
            let it = bounds(words);
            if it.0 < left || it.1 < top || it.2 > right || it.3 > bottom {
                faults.push(format!("the words leave {}", one["id"]));
            }
        }
    }
    faults
}

#[test]
fn a_diagram_reads_back_as_it_was_given() {
    let scene = again(flow());
    assert_eq!(faults(&scene), [""; 0]);
    let mut told = scene.outline(&Map::new());
    for edge in told["edges"].as_array_mut().unwrap() {
        edge.as_object_mut().unwrap().remove("id").unwrap();
    }
    assert_eq!(
        told["nodes"][0],
        json!({ "id": "start", "text": "Order comes in", "shape": "ellipse", "color": "green" })
    );
    assert_eq!(told["nodes"][1]["shape"], json!("diamond"));
    assert_eq!(
        told["edges"][1],
        json!({ "from": "stock", "to": "ship", "text": "yes" })
    );
    assert_eq!(told["edges"].as_array().unwrap().len(), 5);
    assert_eq!(told["texts"], json!([]));
    assert!(scene
        .all_text()
        .contains("Pack it and ship it to the customer before noon"));
    // Arrows end at the edges of their boxes and the order keys go up.
    let arrow = scene
        .shown()
        .find(|it| text(it, "type") == "arrow")
        .unwrap();
    let (start, stock) = (scene.get("start").unwrap(), scene.get("stock").unwrap());
    assert!(number(arrow, "y") > bounds(start).3);
    assert!(number(arrow, "y") + number(arrow, "height") < bounds(stock).1);
    let keys: Vec<_> = scene.elements.iter().map(|it| text(it, "index")).collect();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{keys:?}");
}

#[test]
fn an_edit_leaves_what_it_does_not_name() {
    let state = flow().write(&[]);
    let mut scene = Scene::read(&state);
    let before: HashMap<String, Value> = scene
        .elements
        .iter()
        .map(|it| (text(it, "id").into(), it.clone()))
        .collect();
    let edit = json!({
        "add_nodes": [{ "id": "mail", "text": "Write a mail" }, { "id": "end", "text": "Done", "shape": "text" }],
        "add_edges": [{ "from": "ship", "to": "mail" }, { "from": "mail", "to": "end", "heads": "both" }],
        "change": [{ "id": "wait", "text": "Wait for the next delivery from the warehouse in the north", "color": "red" }],
        "remove": ["start"],
    });
    change(&mut scene, edit).unwrap();
    let scene = Scene::read(&scene.write(&state));
    assert_eq!(faults(&scene), [""; 0]);
    let told = scene.outline(&Map::new());
    let ids: Vec<_> = told["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["id"].clone())
        .collect();
    assert_eq!(json!(ids), json!(["stock", "ship", "wait", "mail", "end"]));
    assert_eq!(told["nodes"][2]["color"], json!("red"));
    let wait = size(scene.get("wait").unwrap());
    assert!(wait.width > wait.height, "{wait:?}");
    assert_eq!(told["edges"].as_array().unwrap().len(), 6);
    assert_eq!(told["edges"][5]["heads"], json!("both"));
    assert_eq!(scene.get("ship").unwrap()["x"], before["ship"]["x"]);
    for id in ["start", "stock", "wait"] {
        let now = scene
            .elements
            .iter()
            .find(|it| text(it, "id") == id)
            .unwrap();
        assert!(
            number(now, "version") > number(&before[id], "version"),
            "{id}"
        );
    }
    let bound = scene.get("stock").unwrap()["boundElements"]
        .as_array()
        .unwrap();
    assert_eq!(bound.len(), 4);
}

#[test]
fn a_step_between_two_others_has_arrows_that_cross_no_box() {
    let edges = json!([
        { "from": "build", "to": "test" },
        { "from": "test", "to": "ship", "text": "passes" },
        { "from": "test", "to": "fix", "text": "fails" },
        { "from": "fix", "to": "build" },
    ]);
    let nodes = json!([
        { "id": "build", "text": "Build" },
        { "id": "test", "text": "Test", "shape": "diamond" },
        { "id": "fix", "text": "Fix the bug and tell Lee" },
        { "id": "ship", "text": "Ship" },
    ]);
    for direction in ["down", "right"] {
        let mut scene = drawn(nodes.clone(), edges.clone(), direction);
        let old = scene.outline(&Map::new())["edges"][1]["id"].clone();
        let edit = json!({
            "add_nodes": [
                { "id": "review", "text": "Security review" },
                { "id": "tell", "text": "Announce" },
                { "id": "watch", "text": "Watch the logs" },
            ],
            "add_edges": [
                { "from": "ship", "to": "tell" },
                { "from": "ship", "to": "watch" },
                { "from": "test", "to": "review", "text": "passes" },
                { "from": "review", "to": "ship" },
            ],
            "remove": [old],
            "direction": direction,
        });
        change(&mut scene, edit).unwrap();
        assert_eq!(faults(&scene), [""; 0]);
        let at = |id: &str| middle(scene.get(id).unwrap());
        for (from, to) in [
            ("test", "review"),
            ("review", "ship"),
            ("ship", "tell"),
            ("ship", "watch"),
        ] {
            for other in scene.nodes() {
                let crossed = passes((at(from), at(to)), &bounds(other));
                assert!(
                    !crossed,
                    "{direction}: {from} to {to} crosses {}",
                    other["id"]
                );
            }
        }
    }
}

#[test]
fn what_people_drew_stays_and_counts() {
    let words = |id: &str, text: &str, x: f64| json!({ "id": id, "type": "text", "text": text, "x": x, "y": 20, "width": 50, "height": 25 });
    let state = yrs_doc::write_maps(
        &[],
        &[
            (
                ELEMENTS,
                "a".into(),
                json!({
                    "id": "a", "type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 60,
                    "version": 7, "backgroundColor": "#123456",
                }),
            ),
            (ELEMENTS, "b".into(), words("b", "Over it", 20.0)),
            (ELEMENTS, "c".into(), words("c", "Loose", 500.0)),
            (
                ELEMENTS,
                "d".into(),
                json!({
                    "id": "d", "type": "freedraw", "x": 0, "y": 200, "width": 10, "height": 10,
                    "points": [[0, 0], [10, 10]],
                }),
            ),
            (
                ELEMENTS,
                "e".into(),
                json!({
                    "id": "e", "type": "image", "x": 0, "y": 300, "width": 10, "height": 10,
                    "fileId": "f",
                }),
            ),
        ],
    );
    let mut scene = Scene::read(&state);
    let files = json!({ "f": { "assetId": "asset_1" } });
    let told = scene.outline(files.as_object().unwrap());
    assert_eq!(
        told,
        json!({
            "nodes": [{ "id": "a", "text": "Over it", "shape": "rectangle", "color": "#123456" }],
            "edges": [],
            "texts": [{ "id": "c", "text": "Loose" }],
            "images": ["asset_1"],
            "other": { "freedraw": 1 },
        })
    );
    let edit = json!({
        "add_nodes": [{ "id": "new", "text": "New" }],
        "change": [{ "id": "a", "text": "Changed" }, { "id": "c", "text": "" }],
    });
    change(&mut scene, edit).unwrap();
    let scene = Scene::read(&scene.write(&state));
    assert_eq!(text(scene.get("b").unwrap(), "text"), "Changed");
    assert!(scene.get("c").is_none());
    assert!(number(scene.get("new").unwrap(), "y") > 300.0);
}

#[test]
fn a_wrong_edit_says_what_is_wrong() {
    let refusal = |edit: Value| {
        let mut scene = flow();
        change(&mut scene, edit).unwrap_err().to_string()
    };
    let node = |id: &str| json!({ "add_nodes": [{ "id": id, "text": "" }] });
    assert!(refusal(node("wait")).contains("already"));
    assert!(refusal(node("a b")).contains("letters"));
    assert!(refusal(json!({ "add_edges": [{ "from": "wait", "to": "x" }] })).contains("\"x\""));
    assert!(refusal(json!({ "remove": ["x"] })).contains("no \"x\""));
    assert!(refusal(json!({ "change": [{ "id": "x" }] })).contains("no \"x\""));
}

#[test]
fn arranging_places_all_boxes_anew() {
    let mut scene = flow();
    scene.put("wait", (0.0, 0.0));
    scene.put("ship", (0.0, 0.0));
    assert_ne!(faults(&scene), [""; 0]);
    change(&mut scene, json!({ "arrange": true, "direction": "right" })).unwrap();
    assert_eq!(faults(&scene), [""; 0]);
    let left = |id: &str| bounds(scene.get(id).unwrap()).0;
    assert!(left("start") < left("stock") && left("stock") < left("ship"));
}

#[test]
fn order_keys_go_on_like_those_of_the_app() {
    for (last, next) in [
        ("", "a0"),
        ("Zz", "a0"),
        ("a0", "a1"),
        ("a9", "aA"),
        ("aZ", "aa"),
        ("aV5", "aW"),
        ("az", "b00"),
        ("b0z", "b10"),
        ("bzz", "c000"),
    ] {
        assert_eq!(index_after(last), next, "{last}");
    }
}

#[test]
fn a_drawing_loads_no_file_of_this_computer() {
    let dir = std::env::temp_dir().join(new_id());
    let red = tiny_skia::Color::from_rgba8(255, 0, 0, 255);
    let mut picture = tiny_skia::Pixmap::new(10, 10).unwrap();
    picture.fill(red);
    picture.save_png(&dir).unwrap();
    let shows_red = |link: &str| {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">\
             <image width=\"10\" height=\"10\" href=\"{link}\"/></svg>"
        );
        let drawn = picture::svg(svg.as_bytes(), 10).unwrap();
        drawn.pixel(5, 5).unwrap().green() == 0
    };
    assert!(!shows_red(dir.to_str().unwrap()));
    let inside = super::super::files::as_address("image/png", &std::fs::read(&dir).unwrap());
    assert!(shows_red(&inside));
    std::fs::remove_file(dir).unwrap();
}
