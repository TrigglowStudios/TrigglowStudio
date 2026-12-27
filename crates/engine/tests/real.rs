//! With a real libobs and a screen: `cargo test -p studio-engine -- --ignored --nocapture`, with `TRIGGLOW_OBS_DIR` at
//! an unpacked OBS on Windows. `TRIGGLOW_TEST_SHOTS`: a folder for what it draws, to look at.
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use studio_core::studio::editor::{Arrange, Editor, Move, Rect};
use studio_core::studio::scenes::{Collection, HERE, Hotkeys, Scene, Size, new_id};
use studio_core::studio::settings::Broadcast;
use studio_engine::{DelayNote, DelayState, Engine, Out, Signal, Start, What};

fn wait(e: &Engine, seconds: u64, all: &mut Vec<Signal>, until: impl Fn(&Signal) -> bool) -> Signal {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        for s in e.signals() {
            println!("{s:?}");
            all.push(s.clone());
            if until(&s) {
                return s;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("it never came: {all:?}");
}

#[test]
#[ignore]
fn shows_records_and_streams() {
    let shots = PathBuf::from(std::env::var("TRIGGLOW_TEST_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("trigglow-engine").to_string_lossy().into_owned()));
    std::fs::create_dir_all(&shots).unwrap();
    let dir = PathBuf::from(std::env::var("TRIGGLOW_OBS_DIR").unwrap_or_default());
    let canvas = Size::new(1280., 720.);
    let mut settings = Broadcast::new(&shots.join("rec").to_string_lossy());
    settings.update(&json!({ "output": "1280x720", "fps": 30, "bitrate": 2500, "encoder": "obs_x264" }));
    let mut engine = Engine::start(&Start { dir: &dir, data: &shots.join("data"), locale: "es-ES", canvas }, &settings).unwrap();
    println!("{:?}", engine.encoders());
    assert!(engine.has("color_source_v3") && !engine.has("color_source_v99x"));

    let scene = Scene { id: new_id("scn"), name: "A".into(), items: Vec::new(), folders: Vec::new(), transition: None };
    let mut e = Editor::new(Collection::new(canvas, "A".into(), Vec::new(), vec![scene], Hotkeys::new()), HERE);
    // Three blocks of colour, the last one on top.
    let block = |e: &mut Editor, engine: &mut Engine, name: &str, colour: u32, r: Rect| {
        e.add_source("color_source_v3", name);
        e.set_settings(name, None, json!({ "color": colour, "width": 100, "height": 100 }).as_object().unwrap().clone());
        engine.show(e);
        let id = e.scene().items.last().unwrap().id;
        e.set_outline(id, r, "");
        engine.show(e);
        id
    };
    let red = block(&mut e, &mut engine, "Red", 0xff00_00ff, Rect { x: 0., y: 0., width: 640., height: 720. });
    let green = block(&mut e, &mut engine, "Green", 0xff00_ff00, Rect { x: 320., y: 180., width: 640., height: 360. });
    block(&mut e, &mut engine, "Blue", 0xffff_0000, Rect { x: 600., y: 300., width: 80., height: 80. });
    assert_eq!(e.natural_size(e.item(red).unwrap()), Size::new(100., 100.), "the engine says how big they are");

    // What is at a point of the picture: red, green, blue.
    let at = |engine: &Engine, x: u32, y: u32| {
        std::thread::sleep(Duration::from_millis(250));
        let p = engine.picture(1280).unwrap();
        let i = ((y * p.width + x) * 4) as usize;
        [p.bgra[i + 2] > 128, p.bgra[i + 1] > 128, p.bgra[i] > 128]
    };
    const RED: [bool; 3] = [true, false, false];
    const GREEN: [bool; 3] = [false, true, false];
    const BLUE: [bool; 3] = [false, false, true];
    assert_eq!([at(&engine, 100, 100), at(&engine, 400, 200), at(&engine, 640, 340), at(&engine, 1200, 600)], [RED, GREEN, BLUE, [false; 3]]);
    // Order, turning, hiding and undoing.
    e.move_item(green, Move::Bottom);
    engine.show(&mut e);
    assert_eq!([at(&engine, 400, 200), at(&engine, 800, 200)], [RED, GREEN]);
    e.arrange(green, Arrange::RotateRight);
    engine.show(&mut e);
    assert_eq!([at(&engine, 700, 60), at(&engine, 900, 360)], [GREEN, [false; 3]]);
    e.undo();
    e.undo();
    e.set_visible(red, false);
    engine.show(&mut e);
    assert_eq!([at(&engine, 100, 100), at(&engine, 400, 200)], [[false; 3], GREEN]);

    // Filters, in their order: the last one to run wins.
    let filter = |e: &mut Editor, engine: &mut Engine, name: &str, by: f64| {
        e.add_filter("Green", "color_filter_v2", name);
        engine.show(e);
        let id = e.source("Green").unwrap().id.clone();
        assert!(engine.properties(&id, Some(name)).iter().any(|p| p.name == "opacity" && p.range.1 == 1.));
        let now = engine.set_property(&id, Some(name), "opacity", &json!(by)).unwrap();
        assert_eq!(now["opacity"], json!(by));
        e.set_settings("Green", Some(name), now);
        engine.show(e);
    };
    filter(&mut e, &mut engine, "Gone", 0.);
    assert_eq!(at(&engine, 400, 200), [false; 3]);
    filter(&mut e, &mut engine, "Whole", 1.);
    e.move_filter("Green", "Whole", true);
    engine.show(&mut e);
    e.enable_filter("Green", "Gone", false);
    engine.show(&mut e);
    assert_eq!(at(&engine, 400, 200), GREEN);
    e.remove_filter("Green", "Gone");
    engine.show(&mut e);

    // Another scene, with this one inside.
    e.add_scene("B");
    e.add_existing("A");
    let nested = e.scene().items[0].id;
    e.set_outline(nested, Rect { x: 0., y: 0., width: 320., height: 180. }, "");
    engine.show(&mut e);
    std::thread::sleep(Duration::from_millis(600)); // fading
    assert_eq!([at(&engine, 110, 50), at(&engine, 400, 200)], [GREEN, [false; 3]]);
    e.select_scene("A");
    engine.show(&mut e);
    engine.screenshot(&shots.join("scene.png")).unwrap();

    // Recording, with its mp4 copy, and the replay buffer next to it with the same encoder.
    let mut all = Vec::new();
    engine.start_recording().unwrap();
    engine.start_replay(10).unwrap();
    wait(&engine, 10, &mut all, |s| *s == Signal(Out::Replay, What::Started));
    std::thread::sleep(Duration::from_secs(4));
    assert!(!engine.set_settings(&Broadcast { fps: 60., ..settings.clone() }), "not while recording");
    let stats = engine.stats();
    println!("{stats:?}");
    assert!(stats.fps > 20. && stats.record_bytes > 0 && stats.memory > 0 && stats.disk_free > 0);
    assert!(engine.save_replay());
    wait(&engine, 10, &mut all, |s| matches!(s, Signal(Out::Replay, What::Saved(_))));
    let replay = engine.last_replay().unwrap();
    assert!(std::fs::metadata(&replay).unwrap().len() > 1000, "{replay}");
    engine.stop(Out::Record);
    let Signal(_, What::Copied(Ok(mp4))) = wait(&engine, 15, &mut all, |s| matches!(s, Signal(_, What::Copied(_)))) else { panic!() };
    assert!(std::fs::metadata(&mp4).unwrap().len() > 1000, "{mp4}");
    engine.stop(Out::Replay);
    wait(&engine, 10, &mut all, |s| *s == Signal(Out::Replay, What::Stopped(Ok(()))));

    // Streaming, to a server of our own if there is one, and to nobody.
    if let Ok(server) = std::env::var("TRIGGLOW_TEST_RTMP") {
        engine.start_stream(&server, "key").unwrap();
        wait(&engine, 15, &mut all, |s| *s == Signal(Out::Stream, What::Started));
        std::thread::sleep(Duration::from_secs(5));
        let stats = engine.stats();
        println!("{stats:?}");
        assert!(stats.stream_kbps > 0 && stats.dropped.1 > 60);
        engine.stop(Out::Stream);
        wait(&engine, 10, &mut all, |s| *s == Signal(Out::Stream, What::Stopped(Ok(()))));
    }
    engine.start_stream("rtmp://127.0.0.1:9/x", "key").unwrap();
    wait(&engine, 20, &mut all, |s| matches!(s, Signal(Out::Stream, What::Stopped(Err(_)))));
    drop(engine);
    println!("done");
}

/// Also needs the plugin's core among the engine's plugins (`<TRIGGLOW_OBS_DIR>/obs-plugins/64bit`), and to be alone:
/// `cargo test -p studio-engine goes_out_later -- --ignored`.
#[test]
#[ignore]
fn goes_out_later() {
    let shots = PathBuf::from(std::env::var("TRIGGLOW_TEST_SHOTS").unwrap_or_else(|_| std::env::temp_dir().join("trigglow-delay").to_string_lossy().into_owned()));
    std::fs::create_dir_all(&shots).unwrap();
    let dir = PathBuf::from(std::env::var("TRIGGLOW_OBS_DIR").unwrap_or_default());
    let canvas = Size::new(1280., 720.);
    let mut settings = Broadcast::new(&shots.join("rec").to_string_lossy());
    settings.update(&json!({ "output": "1280x720", "fps": 30, "encoder": "obs_x264", "transition": "cut", "dynDelaySeconds": 3 }));
    let mut engine = Engine::start(&Start { dir: &dir, data: &shots.join("data"), locale: "es-ES", canvas }, &settings).unwrap();
    assert!(engine.has_delay());
    assert_eq!(engine.set_delay(true), Err("delay_live_scene"), "nobody has said which one");

    let scene = |name: &str| Scene { id: new_id("scn"), name: name.into(), items: Vec::new(), folders: Vec::new(), transition: None };
    let (live, wait, other) = (scene("Live"), scene("Wait"), scene("Other"));
    settings.update(&json!({ "dynDelayLive": live.id, "dynDelayLoading": wait.id }));
    assert!(engine.set_settings(&settings));
    let ids = [live.id.clone(), wait.id.clone(), other.id.clone()];
    let mut e = Editor::new(Collection::new(canvas, "Live".into(), Vec::new(), vec![live, wait, other], Hotkeys::new()), HERE);
    let paint = |e: &mut Editor, name: &str, colour: u32| e.set_settings(name, None, json!({ "color": colour, "width": 1280, "height": 720 }).as_object().unwrap().clone());
    for (scene, colour) in [("Other", 0xff00_00ff_u32), ("Wait", 0xffff_0000), ("Live", 0xff00_ff00)] {
        e.select_scene(scene);
        e.add_source("color_source_v3", &format!("Of {scene}"));
        paint(&mut e, &format!("Of {scene}"), colour);
        engine.show(&mut e);
    }
    // Red, green, blue, in the middle of what goes out.
    let now = |engine: &Engine| {
        std::thread::sleep(Duration::from_millis(400));
        let p = engine.picture(1280).unwrap();
        let i = (360 * p.width as usize + 640) * 4;
        [p.bgra[i + 2] > 128, p.bgra[i + 1] > 128, p.bgra[i] > 128]
    };
    const RED: [bool; 3] = [true, false, false];
    const GREEN: [bool; 3] = [false, true, false];
    const BLUE: [bool; 3] = [false, false, true];
    assert_eq!(now(&engine), GREEN);

    let v = engine.set_delay(true).unwrap();
    assert_eq!((v.state, v.behind), (DelayState::Filling(3), 3));
    assert_eq!(now(&engine), BLUE, "the other scene, while it fills");
    let start = Instant::now();
    while engine.delay().unwrap().state != DelayState::On {
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(now(&engine), GREEN);
    engine.screenshot(&shots.join("delay.png")).unwrap();
    // What changes is seen three seconds later.
    paint(&mut e, "Of Live", 0xff00_ffff);
    engine.show(&mut e);
    assert_eq!(now(&engine), GREEN);
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(now(&engine), [true, true, false]);
    // Another scene goes out as it is, and that one late again; also with another transition.
    e.select_scene("Other");
    engine.show(&mut e);
    assert_eq!(now(&engine), RED);
    settings.update(&json!({ "transition": "fade" }));
    engine.set_settings(&settings);
    e.select_scene("Live");
    paint(&mut e, "Of Live", 0xff00_ff00);
    engine.show(&mut e);
    assert_eq!(now(&engine), [true, true, false], "still as it was");
    engine.start_recording().unwrap();
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!((now(&engine), engine.delay().unwrap().state), (GREEN, DelayState::On));
    engine.stop(Out::Record);

    let v = engine.set_delay(false).unwrap();
    println!("{v:?}");
    assert_eq!((v.state, v.back_to.as_ref()), (DelayState::Off, Some(&ids[0])));
    paint(&mut e, "Of Live", 0xff00_00ff);
    engine.show(&mut e);
    assert_eq!(now(&engine), RED, "right away");

    // Other scenes take the place of these while it is on.
    engine.set_delay(true).unwrap();
    engine.end_delay();
    let mut e = Editor::new(Collection::new(canvas, "New".into(), Vec::new(), vec![scene("New")], Hotkeys::new()), HERE);
    engine.show(&mut e);
    let v = engine.delay().unwrap();
    assert_eq!((v.state, v.note), (DelayState::Off, Some(DelayNote::Stopped("studio.delayCollection"))));
    assert_eq!(now(&engine), [false; 3]);
}

/// Streams, records and keeps the replays for `TRIGGLOW_TEST_MINUTES`, with the streamer going from a scene to another:
/// nothing stops, and it doesn't take more and more memory.
#[test]
#[ignore]
fn lasts() {
    let (Ok(minutes), Ok(server)) = (std::env::var("TRIGGLOW_TEST_MINUTES"), std::env::var("TRIGGLOW_TEST_RTMP")) else { return };
    let end = Instant::now() + Duration::from_secs(60 * minutes.parse::<u64>().unwrap());
    let folder = std::env::temp_dir().join(format!("trigglow-lasts-{}", std::process::id()));
    let dir = PathBuf::from(std::env::var("TRIGGLOW_OBS_DIR").unwrap_or_default());
    let canvas = Size::new(1280., 720.);
    let mut settings = Broadcast::new(&folder.join("rec").to_string_lossy());
    settings.update(&json!({ "output": "1280x720", "fps": 30, "bitrate": 1500, "encoder": "obs_x264", "transition": "fade" }));
    let mut engine = Engine::start(&Start { dir: &dir, data: &folder.join("data"), locale: "es-ES", canvas }, &settings).unwrap();
    let scene = |name: &str| Scene { id: new_id("scn"), name: name.into(), items: Vec::new(), folders: Vec::new(), transition: None };
    let mut e = Editor::new(Collection::new(canvas, "One".into(), Vec::new(), vec![scene("One"), scene("Two")], Hotkeys::new()), HERE);
    for (name, colour) in [("One", 0xff00_00ff_u32), ("Two", 0xff00_ff00)] {
        e.select_scene(name);
        e.add_source("color_source_v3", &format!("Of {name}"));
        e.set_settings(&format!("Of {name}"), None, json!({ "color": colour, "width": 1280, "height": 720 }).as_object().unwrap().clone());
    }
    engine.show(&mut e);
    engine.start_stream(&server, "key").unwrap();
    engine.start_recording().unwrap();
    engine.start_replay(30).unwrap();
    let (mut memory, mut turn) = (Vec::new(), 0);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_secs(5));
        turn += 1;
        e.select_scene(if turn % 2 == 0 { "One" } else { "Two" });
        engine.show(&mut e);
        for signal in engine.signals() {
            println!("{signal:?}");
            assert!(!matches!(signal.1, What::Stopped(_)), "{signal:?}");
        }
        if turn % 12 == 0 {
            let stats = engine.stats();
            println!("{} min: {stats:?}", turn / 12);
            memory.push(stats.memory);
        }
    }
    // The first minutes fill the replays.
    let (early, late) = (memory[memory.len() / 4], memory[memory.len() - 1]);
    assert!(late < early + early / 10, "from {early} to {late}");
    drop(engine);
    std::fs::remove_dir_all(folder).unwrap();
}
