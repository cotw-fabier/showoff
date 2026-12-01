//! Live annotation (M6, `WAVE_20261201065826.md`), over a fake screen.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::json;
use showoff_annot::{Command, Rect as AnnotRect, Shape};
use showoff_types::{
    ErrorCode, Event, GesturePhase, LiveAnnotRequest, LiveGestureRequest, LiveHitTestRequest,
    LiveMode, LiveOwner, LivePointer, LivePointerRequest, LiveStartRequest, LiveToolRequest,
    PixelPoint,
};
use tokio::sync::broadcast;

use super::*;
use crate::live_screen::{
    LensSink, LiveLensStream, LiveScreen, LiveWatch, LiveWindow, LiveWindowState, WatchSink,
};

/// One window at a fixed frame; the test drives the watcher by hand.
#[derive(Default)]
struct FakeScreen {
    window: Mutex<Option<LiveWindow>>,
    sink: Arc<Mutex<Option<WatchSink>>>,
    watched: Arc<Mutex<Vec<u32>>>,
    watches: Mutex<u32>,
}

struct FakeWatch {
    watched: Arc<Mutex<Vec<u32>>>,
    sink: Arc<Mutex<Option<WatchSink>>>,
}

impl LiveWatch for FakeWatch {
    fn set_ids(&self, ids: &[u32]) {
        *self.watched.lock() = ids.to_vec();
    }
}

impl Drop for FakeWatch {
    fn drop(&mut self) {
        self.watched.lock().clear();
        *self.sink.lock() = None;
    }
}

struct FakeLens;

impl LiveLensStream for FakeLens {
    fn move_to(&self, _display: u32) -> Result<(), showoff_types::CoreError> {
        Ok(())
    }
    fn display(&self) -> u32 {
        1
    }
    fn size_px(&self) -> (u32, u32) {
        (3024, 1964)
    }
}

impl LiveScreen for FakeScreen {
    fn window_at(&self, x: f64, y: f64) -> Option<LiveWindow> {
        let w = (*self.window.lock())?;
        w.frame
            .contains(showoff_annot::Point::new(x, y))
            .then_some(w)
    }
    fn watch(&self, ids: &[u32], sink: WatchSink) -> Box<dyn LiveWatch> {
        *self.watches.lock() += 1;
        *self.watched.lock() = ids.to_vec();
        *self.sink.lock() = Some(sink);
        Box::new(FakeWatch {
            watched: self.watched.clone(),
            sink: self.sink.clone(),
        })
    }
    fn lens(
        &self,
        _display: u32,
        _sink: LensSink,
    ) -> Result<Box<dyn LiveLensStream>, showoff_types::CoreError> {
        Ok(Box::new(FakeLens))
    }
}

impl FakeScreen {
    fn fire(&self, states: Vec<LiveWindowState>) {
        // Called without the slot locked: the watch may be dropped meanwhile.
        let sink = self.sink.lock().take();
        if let Some(sink) = sink {
            sink(states);
            let mut slot = self.sink.lock();
            if slot.is_none() && !self.watched.lock().is_empty() {
                *slot = Some(sink);
            }
        }
    }
}

fn live_core() -> (Core, Arc<FakeScreen>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let screen = Arc::new(FakeScreen::default());
    let services = Services {
        live: screen.clone(),
        ..Services::unsupported()
    };
    (Core::open_at(paths(&dir), services), screen, dir)
}

fn g(phase: GesturePhase, x: f64, y: f64) -> LiveGestureRequest {
    LiveGestureRequest {
        phase,
        point: PixelPoint { x, y },
        host_ns: 0,
        shift: false,
        alt: false,
    }
}

async fn stroke(core: &Core, points: &[(f64, f64)]) {
    let (first, rest) = points.split_first().unwrap();
    core.live_gesture(g(GesturePhase::Begin, first.0, first.1))
        .await
        .unwrap();
    for p in rest {
        core.live_gesture(g(GesturePhase::Move, p.0, p.1))
            .await
            .unwrap();
    }
    let last = points.last().unwrap();
    core.live_gesture(g(GesturePhase::End, last.0, last.1))
        .await
        .unwrap();
}

async fn tool(core: &Core, name: &str) {
    core.live_tool(LiveToolRequest {
        tool: Some(name.into()),
        ..LiveToolRequest::default()
    })
    .await
    .unwrap();
}

/// The events that arrive within `wait`.
async fn collect(events: &mut broadcast::Receiver<Event>, wait: Duration) -> Vec<Event> {
    let mut out = Vec::new();
    let until = tokio::time::Instant::now() + wait;
    while let Ok(Ok(e)) = tokio::time::timeout_at(until, events.recv()).await {
        out.push(e);
    }
    out
}

#[tokio::test]
async fn strokes_undo_redo_and_clear() {
    let (core, _screen, _dir) = live_core();
    // Nothing runs yet: acting on it finds nothing; reading is fine.
    let err = core.live_clear().await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(core.live_scene().await.unwrap().objects.is_empty());
    let mut events = core.subscribe();
    let state = core.live_start(LiveStartRequest::default()).await.unwrap();
    assert_eq!(state.state, LiveMode::Drawing);
    assert_eq!(state.tool, "pen");
    assert_eq!(state.objects, 0);
    assert!(!state.recording);

    stroke(&core, &[(10.0, 10.0), (20.0, 12.0), (30.0, 18.0)]).await;
    let scene = core.live_scene().await.unwrap();
    assert_eq!(scene.objects.len(), 1);
    assert!(!scene.objects[0].prims.is_empty());
    assert_eq!(scene.objects[0].prims[0]["kind"], "polygon");
    let state = core.live_undo(false).await.unwrap();
    assert_eq!(
        (state.objects, state.can_undo, state.can_redo),
        (0, false, true)
    );
    let state = core.live_undo(true).await.unwrap();
    assert_eq!(state.objects, 1);

    // A click with a shape tool draws nothing; a drag does.
    tool(&core, "rectangle").await;
    stroke(&core, &[(50.0, 50.0), (51.0, 50.0)]).await;
    assert_eq!(core.live_scene().await.unwrap().objects.len(), 1);
    let mut square = g(GesturePhase::Begin, 100.0, 100.0);
    core.live_gesture(square).await.unwrap();
    square.phase = GesturePhase::End;
    square.point = PixelPoint { x: 160.0, y: 120.0 };
    square.shift = true;
    let reply = core.live_gesture(square).await.unwrap();
    assert!(reply.scene_changed);
    assert_eq!(reply.state.objects, 2);
    let doc = core.overlay.scene();
    assert_eq!(doc.objects.len(), 2);
    let hit = core
        .live_hit_test(LiveHitTestRequest {
            point: PixelPoint { x: 160.0, y: 130.0 },
            tolerance: 4.0,
        })
        .await
        .unwrap();
    assert_eq!(hit.ids.len(), 1, "the square's right edge (60 x 60)");

    let state = core.live_clear().await.unwrap();
    assert_eq!(state.objects, 0);
    let state = core.live_undo(false).await.unwrap();
    assert_eq!(state.objects, 2);

    // Events: states, and scenes no more than about 60 a second.
    let got = collect(&mut events, Duration::from_millis(100)).await;
    assert!(
        got.iter()
            .any(|e| matches!(e, Event::LiveState { state: Some(_) }))
    );
    assert!(got.iter().any(|e| matches!(e, Event::LiveScene(_))));
    core.live_stop().await.unwrap();
    let got = collect(&mut events, Duration::from_millis(50)).await;
    assert!(got.contains(&Event::LiveState { state: None }));
    // Stop is idempotent.
    core.live_stop().await.unwrap();
}

#[tokio::test]
async fn scenes_are_coalesced() {
    let (core, _screen, _dir) = live_core();
    core.live_start(LiveStartRequest::default()).await.unwrap();
    let mut events = core.subscribe();
    let started = Instant::now();
    core.live_gesture(g(GesturePhase::Begin, 0.0, 0.0))
        .await
        .unwrap();
    for i in 0..200 {
        core.live_gesture(g(GesturePhase::Move, f64::from(i), f64::from(i % 7)))
            .await
            .unwrap();
    }
    core.live_gesture(g(GesturePhase::End, 200.0, 0.0))
        .await
        .unwrap();
    let elapsed = started.elapsed();
    let got = collect(&mut events, Duration::from_millis(80)).await;
    let scenes = got
        .iter()
        .filter(|e| matches!(e, Event::LiveScene(_)))
        .count();
    let most = (elapsed.as_secs_f64() / 0.016).ceil() as usize + 2;
    assert!(
        scenes >= 1 && scenes <= most,
        "{scenes} scenes in {elapsed:?}"
    );
    // The last scene has the whole stroke.
    let last = got
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::LiveScene(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(last, core.live_scene().await.unwrap());
}

#[tokio::test]
async fn a_gesture_round_trip_with_200_objects() {
    let (core, _screen, _dir) = live_core();
    core.live_start(LiveStartRequest::default()).await.unwrap();
    for i in 0..200 {
        let y = f64::from(i) * 3.0;
        stroke(&core, &[(0.0, y), (40.0, y + 1.0), (80.0, y)]).await;
    }
    core.live_scene().await.unwrap();
    core.live_gesture(g(GesturePhase::Begin, 500.0, 500.0))
        .await
        .unwrap();
    let mut worst = Duration::ZERO;
    for i in 0..50 {
        let t = Instant::now();
        core.live_gesture(g(GesturePhase::Move, 500.0 + f64::from(i), 510.0))
            .await
            .unwrap();
        worst = worst.max(t.elapsed());
    }
    eprintln!("live.gesture with 200 objects: worst {worst:?}");
    // The budget is 4 ms (release); a debug build gets some slack.
    assert!(worst < Duration::from_millis(40), "{worst:?}");
}

#[tokio::test]
async fn drawings_over_a_window_follow_it_and_go_with_it() {
    let (core, screen, _dir) = live_core();
    *screen.window.lock() = Some(LiveWindow {
        id: 7,
        frame: AnnotRect::new(100.0, 100.0, 400.0, 300.0),
        display: 1,
    });
    core.live_start(LiveStartRequest::default()).await.unwrap();
    // Over the desktop: no window owns it, nothing is watched.
    stroke(&core, &[(10.0, 10.0), (30.0, 30.0)]).await;
    assert!(screen.watched.lock().is_empty());
    assert_eq!(*screen.watches.lock(), 0);
    // Over the window: it owns the drawing and is watched.
    stroke(&core, &[(150.0, 150.0), (200.0, 180.0)]).await;
    let scene = core.live_scene().await.unwrap();
    assert_eq!(scene.objects[1].owner, Some(LiveOwner::Window(7)));
    assert_eq!(*screen.watched.lock(), vec![7]);

    let mut events = core.subscribe();
    screen.fire(vec![LiveWindowState {
        id: 7,
        frame: AnnotRect::new(150.0, 120.0, 400.0, 300.0),
        on_screen: true,
        gone: false,
        clip: vec![AnnotRect::new(150.0, 120.0, 400.0, 300.0)],
    }]);
    let got = collect(&mut events, Duration::from_millis(50)).await;
    let geometry = got
        .iter()
        .find_map(|e| match e {
            Event::LiveGeometry(g) => Some(g.clone()),
            _ => None,
        })
        .expect("a geometry event");
    assert_eq!(geometry.windows.len(), 1);
    assert_eq!(
        (geometry.windows[0].dx, geometry.windows[0].dy),
        (50.0, 20.0)
    );
    assert!(geometry.windows[0].visible);
    assert_eq!(core.live_geometry(), geometry);
    // The hit test follows the window.
    let hit = core
        .live_hit_test(LiveHitTestRequest {
            point: PixelPoint { x: 250.0, y: 200.0 },
            tolerance: 8.0,
        })
        .await
        .unwrap();
    assert_eq!(hit.ids.len(), 1);
    // A second drawing on the moved window is stored in its anchored space.
    *screen.window.lock() = Some(LiveWindow {
        id: 7,
        frame: AnnotRect::new(150.0, 120.0, 400.0, 300.0),
        display: 1,
    });
    stroke(&core, &[(300.0, 300.0), (320.0, 310.0)]).await;
    let scene = core.live_scene().await.unwrap();
    let polygon = &scene.objects[2].prims[0]["points"];
    let xs: Vec<f64> = polygon
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p[0].as_f64().unwrap())
        .collect();
    assert!(xs.iter().all(|x| (240.0..=280.0).contains(x)), "{xs:?}");

    // Minimised (or on another Space): `visible:false`, not hit. The
    // watcher reports every watched window each time, so an unchanged
    // report sends nothing.
    let hidden = LiveWindowState {
        id: 7,
        frame: AnnotRect::new(150.0, 120.0, 400.0, 300.0),
        on_screen: false,
        gone: false,
        clip: vec![],
    };
    let mut events = core.subscribe();
    screen.fire(vec![hidden.clone()]);
    screen.fire(vec![hidden.clone()]);
    let geometries: Vec<_> = collect(&mut events, Duration::from_millis(50))
        .await
        .into_iter()
        .filter_map(|e| match e {
            Event::LiveGeometry(g) => Some(g),
            _ => None,
        })
        .collect();
    assert_eq!(geometries.len(), 1, "{geometries:?}");
    assert!(!geometries[0].windows[0].visible);
    assert_eq!(
        (geometries[0].windows[0].dx, geometries[0].windows[0].dy),
        (50.0, 20.0)
    );
    let hit = core
        .live_hit_test(LiveHitTestRequest {
            point: PixelPoint { x: 250.0, y: 200.0 },
            tolerance: 8.0,
        })
        .await
        .unwrap();
    assert!(hit.ids.is_empty());
    // Back (restored, or its Space shown again): visible.
    let back = LiveWindowState {
        on_screen: true,
        clip: vec![AnnotRect::new(150.0, 120.0, 400.0, 300.0)],
        ..hidden
    };
    screen.fire(vec![back]);
    let geometry = core.live_geometry();
    assert!(geometry.windows[0].visible);
    // Closed: its drawings go, and nothing is watched any more.
    screen.fire(vec![LiveWindowState {
        id: 7,
        frame: AnnotRect::new(0.0, 0.0, 0.0, 0.0),
        on_screen: false,
        gone: true,
        clip: vec![],
    }]);
    let scene = core.live_scene().await.unwrap();
    assert_eq!(scene.objects.len(), 1);
    std::thread::sleep(Duration::from_millis(50));
    assert!(screen.watched.lock().is_empty(), "the watch was dropped");
    // And undo does not bring them back.
    core.live_undo(false).await.unwrap();
    core.live_undo(false).await.unwrap();
    assert!(core.live_scene().await.unwrap().objects.is_empty());
}

#[tokio::test]
async fn fading_strokes_leave_by_themselves() {
    let (core, _screen, _dir) = live_core();
    core.set_settings(&json!({"live_fade_hold_ms": 100, "live_fade_out_ms": 50}))
        .await
        .unwrap();
    core.live_start(LiveStartRequest::default()).await.unwrap();
    core.live_tool(LiveToolRequest {
        fade: Some(true),
        ..LiveToolRequest::default()
    })
    .await
    .unwrap();
    stroke(&core, &[(10.0, 10.0), (40.0, 40.0)]).await;
    let scene = core.live_scene().await.unwrap();
    let fade = scene.objects[0].fade.unwrap();
    assert_eq!((fade.hold_ms, fade.out_ms), (100, 50));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(core.live_scene().await.unwrap().objects.is_empty());
    // Undo does not bring a faded stroke back.
    core.live_undo(false).await.unwrap();
    assert!(core.live_scene().await.unwrap().objects.is_empty());
}

#[tokio::test]
async fn an_empty_click_through_screen_ends_live_annotation() {
    let (core, _screen, _dir) = live_core();
    let mut events = core.subscribe();
    core.live_press(crate::live::DRAW_ID).await;
    let state = core.live_scene().await.unwrap();
    assert!(state.objects.is_empty());
    // Drawing -> click-through with drawings: it stays.
    stroke(&core, &[(1.0, 1.0), (9.0, 9.0)]).await;
    core.live_press(crate::live::DRAW_ID).await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert_eq!(s.state, LiveMode::Pointing);
    // Back to drawing and back.
    core.live_press(crate::live::DRAW_ID).await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert_eq!(s.state, LiveMode::Drawing);
    core.live_press(crate::live::DRAW_ID).await;
    // A pointer tool keeps it alive even with nothing drawn.
    core.live_press("live.laser").await;
    core.live_press("live.clear").await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert_eq!(s.pointer, LivePointer::Laser);
    // Laser off, screen empty, click-through: it ends.
    core.live_press("live.laser").await;
    let err = core
        .live_tool(LiveToolRequest::default())
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    let got = collect(&mut events, Duration::from_millis(50)).await;
    assert!(got.contains(&Event::LiveState { state: None }));
}

#[tokio::test]
async fn placed_text_is_edited_by_a_click_or_edit_text() {
    let (core, _screen, _dir) = live_core();
    core.live_start(LiveStartRequest::default()).await.unwrap();
    let set = |id: u64, text: &str| LiveAnnotRequest {
        command: showoff_types::LiveCommand::SetText(showoff_types::LiveSetText {
            kind: showoff_types::SetTextKind::SetText,
            id,
            text: text.into(),
        }),
        gesture: None,
    };
    let text_prim = |scene: &showoff_types::LiveScene| {
        scene.objects[0]
            .prims
            .iter()
            .find(|p| p["kind"] == "text")
            .map(|p| p["text"].as_str().unwrap_or("").to_owned())
    };
    tool(&core, "text").await;
    stroke(&core, &[(100.0, 100.0)]).await;
    let id = core
        .live_tool(LiveToolRequest::default())
        .await
        .unwrap()
        .editing_text
        .expect("typing");
    let s = core.live_annot(set(id, "Hello")).await.unwrap().state;
    assert_eq!(s.editing_text, None);
    // Where the text is drawn: click inside its box.
    let scene = core.live_scene().await.unwrap();
    let rect = &scene.objects[0]
        .prims
        .iter()
        .find(|p| p["kind"] == "text")
        .expect("a text prim")["rect"];
    let at = (
        rect["x"].as_f64().unwrap() + rect["w"].as_f64().unwrap() / 2.0,
        rect["y"].as_f64().unwrap() + rect["h"].as_f64().unwrap() / 2.0,
    );

    // A click with select opens it again; set_text changes it, one undo step.
    tool(&core, "select").await;
    stroke(&core, &[at]).await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert_eq!(s.editing_text, Some(id), "a click on text edits it");
    core.live_annot(set(id, "Hello again")).await.unwrap();
    let scene = core.live_scene().await.unwrap();
    assert_eq!(text_prim(&scene).as_deref(), Some("Hello again"));
    core.live_undo(false).await.unwrap();
    let scene = core.live_scene().await.unwrap();
    assert_eq!(text_prim(&scene).as_deref(), Some("Hello"));

    // A drag with select moves it and does not open it.
    stroke(&core, &[at, (at.0 + 40.0, at.1 + 30.0)]).await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert_eq!(s.editing_text, None, "a drag moves, it does not edit");
    let at = (at.0 + 40.0, at.1 + 30.0);

    // With the text tool, a click on it edits it instead of adding another.
    tool(&core, "text").await;
    stroke(&core, &[at]).await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert_eq!(s.editing_text, Some(id));
    assert_eq!(s.objects, 1, "no new text on top");
    core.live_annot(set(id, "Hello")).await.unwrap();

    // edit_text (Return on the selection) opens it; a stroke is refused.
    let edit = |id: u64| LiveAnnotRequest {
        command: showoff_types::LiveCommand::EditText(showoff_types::LiveEditText {
            kind: showoff_types::EditTextKind::EditText,
            id,
        }),
        gesture: None,
    };
    let reply = core.live_annot(edit(id)).await.unwrap();
    assert_eq!(reply.state.editing_text, Some(id));
    core.live_annot(set(id, "Hello")).await.unwrap();
    tool(&core, "pen").await;
    stroke(&core, &[(500.0, 500.0), (520.0, 520.0)]).await;
    let pen = core.live_scene().await.unwrap().objects[1].id;
    let err = core.live_annot(edit(pen)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn text_is_typed_and_an_empty_one_goes() {
    let (core, _screen, _dir) = live_core();
    core.live_start(LiveStartRequest::default()).await.unwrap();
    tool(&core, "text").await;
    stroke(&core, &[(100.0, 100.0)]).await;
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    let id = s.editing_text.expect("typing");
    let scene = core.live_scene().await.unwrap();
    let Some(obj) = scene.objects.first() else {
        panic!("no text object");
    };
    assert_eq!(obj.id, id);
    // Typing is an update in the object's space.
    let doc_shape = {
        let mut t = showoff_annot::Text::new(showoff_annot::Point::new(100.0, 100.0), "Hello");
        t.font_size = 24.0;
        Shape::Text(t)
    };
    let reply = core
        .live_annot(LiveAnnotRequest {
            command: Command::Update {
                id: showoff_annot::ObjectId(id),
                shape: doc_shape,
            }
            .into(),
            gesture: None,
        })
        .await
        .unwrap();
    assert_eq!(reply.touched, vec![id]);
    // Another text, left empty, goes when the tool changes.
    stroke(&core, &[(300.0, 300.0)]).await;
    assert_eq!(core.live_scene().await.unwrap().objects.len(), 2);
    tool(&core, "pen").await;
    assert_eq!(core.live_scene().await.unwrap().objects.len(), 1);
    // A callout click gets a default box; set_text fills it, keeps its
    // shape, ends typing, and is one undo step.
    tool(&core, "callout").await;
    stroke(&core, &[(400.0, 400.0)]).await;
    assert_eq!(core.live_scene().await.unwrap().objects.len(), 2);
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    let callout = s.editing_text.expect("typing into the callout");
    let set = |id: u64, text: &str| LiveAnnotRequest {
        command: showoff_types::LiveCommand::SetText(showoff_types::LiveSetText {
            kind: showoff_types::SetTextKind::SetText,
            id,
            text: text.into(),
        }),
        gesture: None,
    };
    let reply = core.live_annot(set(callout, "Look here")).await.unwrap();
    assert_eq!(reply.touched, vec![callout]);
    assert_eq!(reply.state.editing_text, None);
    assert_eq!(reply.state.objects, 2);
    let prims = core.live_scene().await.unwrap().objects[1].prims.clone();
    assert!(
        prims
            .iter()
            .any(|p| p["kind"] == "text" && p["text"] == "Look here"),
        "{prims:?}"
    );
    core.live_undo(false).await.unwrap();
    let prims = core.live_scene().await.unwrap().objects[1].prims.clone();
    assert!(
        !prims.iter().any(|p| p["kind"] == "text"),
        "undo takes the text back"
    );
    core.live_undo(true).await.unwrap();
    // An empty text removes the object; set_text on a stroke is refused.
    let reply = core.live_annot(set(callout, "  ")).await.unwrap();
    assert_eq!(reply.state.objects, 1);
    tool(&core, "pen").await;
    stroke(&core, &[(500.0, 500.0), (520.0, 520.0)]).await;
    let pen = core.live_scene().await.unwrap().objects[1].id;
    let err = core.live_annot(set(pen, "x")).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = core.live_annot(set(9999, "x")).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    // Unknown tools are refused.
    let err = core
        .live_tool(LiveToolRequest {
            tool: Some("blur".into()),
            ..LiveToolRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn kept_objects_log_their_lifetimes() {
    let (core, _screen, _dir) = live_core();
    core.live_start(LiveStartRequest::default()).await.unwrap();
    stroke(&core, &[(1.0, 1.0), (9.0, 9.0)]).await;
    core.overlay.keep_begin();
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert!(s.recording);
    stroke(&core, &[(20.0, 20.0), (40.0, 40.0)]).await;
    core.live_clear().await.unwrap();
    core.live_undo(false).await.unwrap();
    // Laser samples while keeping.
    core.live_tool(LiveToolRequest {
        pointer: Some(LivePointer::Laser),
        ..LiveToolRequest::default()
    })
    .await
    .unwrap();
    for i in 0..5 {
        core.live_pointer(LivePointerRequest {
            point: PixelPoint {
                x: f64::from(i) * 10.0,
                y: 5.0,
            },
            host_ns: 0,
        })
        .await
        .unwrap();
    }
    core.live_tool(LiveToolRequest {
        pointer: Some(LivePointer::Spotlight),
        ..LiveToolRequest::default()
    })
    .await
    .unwrap();
    for i in 0..3 {
        core.live_pointer(LivePointerRequest {
            point: PixelPoint {
                x: 300.0 + f64::from(i) * 50.0,
                y: 300.0,
            },
            host_ns: 0,
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let entries = core.overlay.keep_end();
    let s = core.live_tool(LiveToolRequest::default()).await.unwrap();
    assert!(!s.recording);
    // Two strokes ended by the clear, both back after undo (new entries),
    // a laser and a spotlight.
    let strokes: Vec<_> = entries
        .iter()
        .filter(|e| matches!(e.object.shape, Shape::Freehand(_)))
        .collect();
    assert_eq!(strokes.len(), 4, "{entries:#?}");
    assert!(strokes.iter().all(|e| e.end_host_ns.is_some()));
    assert!(
        strokes
            .iter()
            .all(|e| e.end_host_ns.unwrap() >= e.start_host_ns)
    );
    let laser = entries
        .iter()
        .find_map(|e| match &e.object.shape {
            Shape::Laser(l) => Some(l.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(laser.points.len(), 5);
    assert!(laser.points.windows(2).all(|w| w[0].t_us <= w[1].t_us));
    let spot = entries
        .iter()
        .find(|e| matches!(e.object.shape, Shape::Spotlight(_)))
        .unwrap();
    assert_eq!(spot.moves.len(), 2);
    assert_eq!(spot.moves[1].1, 100.0);
    // Nothing is logged when not keeping.
    core.live_pointer(LivePointerRequest {
        point: PixelPoint { x: 1.0, y: 1.0 },
        host_ns: 0,
    })
    .await
    .unwrap();
    assert!(core.overlay.keep_end().is_empty());
}

#[tokio::test]
async fn the_lens_streams_through_the_presenter_token() {
    let (core, _screen, _dir) = live_core();
    let err = core
        .live_lens(showoff_types::LiveLensRequest {
            on: true,
            display: None,
            token: Some(9),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    core.live_start(LiveStartRequest::default()).await.unwrap();
    let reply = core
        .live_lens(showoff_types::LiveLensRequest {
            on: true,
            display: Some(1),
            token: Some(9),
        })
        .await
        .unwrap();
    assert_eq!((reply.token, reply.width, reply.height), (9, 3024, 1964));
    let off = core
        .live_lens(showoff_types::LiveLensRequest {
            on: false,
            display: None,
            token: None,
        })
        .await
        .unwrap();
    assert_eq!((off.token, off.width), (9, 0));
}

#[test]
fn session_shortcuts_are_valid_accelerators() {
    let s = Settings::defaults("/e", "/l");
    showoff_hotkey::validate_accelerator(&s.live_draw_shortcut).unwrap();
    for (_, accelerator) in crate::live::session_bindings(&s.show_hotkey_mods) {
        showoff_hotkey::validate_accelerator(&accelerator).unwrap();
    }
}
