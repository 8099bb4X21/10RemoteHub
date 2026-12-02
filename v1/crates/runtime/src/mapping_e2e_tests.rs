use super::*;
use remotehub_core::gestures::{DOUBLE_INTERVAL_MS, LONG_PRESS_MS};
use remotehub_core::model::GestureSlot;
use serde_json::json;

#[derive(Deserialize)]
struct Case {
    id: String,
    platforms: Vec<String>,
    gestures: Vec<GestureSlot>,
    action: Action,
}

fn text(s: &str) -> Action {
    Action::Text {
        text: s.into(),
        enter: false,
    }
}

fn fixture(case: &Case, slot: GestureSlot) -> RemoteLibrary {
    let mut library: RemoteLibrary = serde_json::from_value(json!({
        "active": "mapping-e2e",
        "remotes": [{
            "id": "mapping-e2e", "name": "E2E",
            "connections": [{"transport":"USB", "vendor":65535, "product":65535}],
            "active_profile_id": "p1",
            "profiles": [
                {"id":"p1", "vendor":65535, "product":65535, "buttons":[
                    {"id":"test", "trigger":"ev:65000"},
                    {"id":"ok", "trigger":"ev:65001", "role":"ok"},
                    {"id":"back", "trigger":"ev:65002", "role":"back"}
                ]},
                {"id":"p2", "vendor":65535, "product":65535}
            ]
        }]
    }))
    .unwrap();
    let remote = library.active_remote_mut().unwrap();
    if case.id == "voice" {
        remote.voice = serde_json::from_value(json!({
            "mic_source": "computer", "preset": "custom", "trigger_keys": ["f8"],
            "trigger_mode": "hold", "record_mode": "hold"
        }))
        .unwrap();
    }
    let profile = remote.active_profile_mut().unwrap();
    let button = &mut profile.buttons[0];
    match slot {
        GestureSlot::Single => {
            button.action = case.action.clone();
            if matches!(case.action, Action::Voice) {
                button.role = "voice".into();
            } else if !matches!(case.action, Action::Mouse { .. }) {
                button.double_action = text("WRONG_GESTURE");
            }
        }
        GestureSlot::Double => {
            button.action = text("WRONG_GESTURE");
            button.double_action = case.action.clone();
            // None is deliberately unassigned. A competing long forces recognition, and
            // None cannot reserve a double tap, so the base slot must be empty in this case.
            if case.action.is_none() {
                button.action = Action::None;
            }
            button.long_action = text("WRONG_GESTURE");
        }
        GestureSlot::Long => {
            button.action = text(if case.id == "repeat_single" {
                "REPEAT"
            } else {
                "WRONG_GESTURE"
            });
            button.double_action = text("WRONG_GESTURE");
            button.long_action = case.action.clone();
        }
    }
    if let Action::NineKey { spec } = &case.action {
        for (index, id) in spec.bindings.values().enumerate() {
            profile.buttons.push(
                serde_json::from_value(
                    json!({"id": id, "trigger": format!("ev:{}", 65003 + index)}),
                )
                .unwrap(),
            );
        }
    }
    library
}

struct Drive<'a> {
    eng: &'a mut RuntimeEngine,
    plat: &'a MockPlatform,
    notes: Vec<UiNotification>,
}

impl Drive<'_> {
    fn edge(&mut self, trigger: &str, down: bool, ms: u64) {
        let trigger = self
            .eng
            .library
            .active_remote()
            .unwrap()
            .active_profile()
            .unwrap()
            .buttons
            .iter()
            .find(|b| b.id == trigger)
            .map(|b| b.trigger.clone());
        let Some(trigger) = trigger else { return };
        let (voice, notes) = self.eng.handle_source_event(
            SourceEvent::Key {
                trigger,
                down,
                raw_packet: None,
            },
            ms,
            self.plat,
        );
        assert_eq!(voice, None, "unexpected hardware voice command");
        self.notes.extend(notes);
    }

    fn tick(&mut self, ms: u64) {
        let (voice, notes) = self.eng.tick(ms, self.plat);
        assert_eq!(voice, None);
        self.notes.extend(notes);
    }

    fn gesture(&mut self, slot: GestureSlot, at: u64) {
        self.edge("test", true, at);
        match slot {
            GestureSlot::Single => {
                self.edge("test", false, at + 40);
                self.tick(at + 40 + DOUBLE_INTERVAL_MS);
            }
            GestureSlot::Double => {
                self.edge("test", false, at + 40);
                self.edge("test", true, at + 110);
                self.edge("test", false, at + 150);
            }
            GestureSlot::Long => {
                self.tick(at + REPEAT_INITIAL_DELAY_MS);
                self.tick(at + REPEAT_INITIAL_DELAY_MS + 80);
                self.tick(at + REPEAT_INITIAL_DELAY_MS + 160);
                self.tick(at + LONG_PRESS_MS);
                self.edge("test", false, at + LONG_PRESS_MS + 20);
            }
        }
        self.tick(at + 820);
    }

    fn tap(&mut self, trigger: &str, at: u64) {
        self.edge(trigger, true, at);
        self.edge(trigger, false, at + 20);
    }
}

fn evidence(case: &Case, slot: GestureSlot, driver: &mut Drive<'_>) -> Vec<String> {
    let keys = |chord: &str| vec![format!("keys:{chord}:down"), format!("keys:{chord}:up")];
    let hud_and_commit = |driver: &mut Drive<'_>, expected| {
        assert_eq!(driver.eng.hud_snapshot(), expected);
        driver.tap("ok", 1900);
        assert_eq!(driver.eng.hud_snapshot(), HudSnapshot::Hidden);
    };
    match &case.action {
        Action::None => vec![],
        Action::Shortcut { keys } => vec![format!("tap:{}", keys.join("+"))],
        Action::Common { target } if target == "app_switcher" => {
            hud_and_commit(driver, HudSnapshot::AppSwitcher);
            let key = if driver.plat.name == "darwin" {
                "cmd"
            } else {
                "alt"
            };
            vec![
                format!("keys:{key}:down"),
                "tap:tab".into(),
                format!("keys:{key}:up"),
            ]
        }
        Action::Common { target } => vec![format!("common:{target}")],
        Action::Hold { target, .. } => {
            if *target == HoldMode::Latch {
                assert_eq!(
                    *driver.plat.calls.lock().unwrap(),
                    ["keys:shift:down"],
                    "latch must survive release"
                );
                driver.gesture(slot, 2000);
            }
            keys("shift")
        }
        Action::ToggleApp { target } => vec![format!("app:{target}")],
        Action::File {
            target,
            application,
        } => vec![format!("file:{target}:{application}")],
        Action::MinimizeWindow => vec!["window:Minimize".into()],
        Action::CloseWindow => vec!["window:Close".into()],
        Action::QuitApp => vec!["window:QuitApp".into()],
        Action::Text { text, enter } => vec![format!("text:{text}:{enter}")],
        Action::Voice => {
            let active: Vec<bool> = driver
                .notes
                .iter()
                .filter_map(|n| match n {
                    UiNotification::VoiceActive { active } => Some(*active),
                    _ => None,
                })
                .collect();
            assert_eq!(active, [true, false]);
            keys("f8")
        }
        Action::Grid { .. } => {
            assert!(matches!(
                driver.eng.hud_snapshot(),
                HudSnapshot::Grid { selected: 0, .. }
            ));
            driver.tap("ok", 1900);
            assert_eq!(driver.eng.hud_snapshot(), HudSnapshot::Hidden);
            vec!["text:GRID:false".into()]
        }
        Action::NineKey { .. } => {
            assert!(matches!(
                driver.eng.hud_snapshot(),
                HudSnapshot::NineKey { .. }
            ));
            driver.tap("nine-6", 1900);
            driver.tap("nine-4", 1950);
            driver.tap("nine-confirm", 2000);
            driver.tap("nine-back", 2050);
            assert_eq!(driver.eng.hud_snapshot(), HudSnapshot::Hidden);
            vec!["text:你:false".into()]
        }
        Action::CheatSheet => {
            assert!(driver.notes.iter().any(|n| matches!(
                n,
                UiNotification::HudChanged(HudSnapshot::CheatSheet { .. })
            )));
            if slot == GestureSlot::Long {
                assert_eq!(driver.eng.hud_snapshot(), HudSnapshot::Hidden);
            }
            vec![]
        }
        Action::Macro { .. } => {
            driver.tick(2100);
            vec!["text:ONE:false".into(), "text:TWO:false".into()]
        }
        Action::CycleProfile => {
            assert_eq!(
                driver
                    .eng
                    .library
                    .active_remote()
                    .unwrap()
                    .active_profile_id,
                "p2"
            );
            assert!(
                std::fs::read_to_string(driver.eng.config_dir.join("remotes.json"))
                    .unwrap()
                    .contains("\"active_profile_id\": \"p2\"")
            );
            vec![]
        }
        Action::UiElement {
            application,
            target,
            spec,
        } => vec![format!("ui:{application}:{target:?}:{}", spec.signature)],
        Action::AppMenu { application, spec } => {
            vec![format!("menu:{application}:{}", spec.path.join("/"))]
        }
        Action::Mouse { target } => vec![
            format!("mouse:{target:?}:true"),
            format!("mouse:{target:?}:false"),
        ],
        Action::MouseMove { .. } => {
            assert!(matches!(
                driver.eng.hud_snapshot(),
                HudSnapshot::MouseMove { .. }
            ));
            driver.tap("back", 2050);
            assert_eq!(driver.eng.hud_snapshot(), HudSnapshot::Hidden);
            vec![]
        }
        Action::MacShortcut { target } => vec![format!("mac:{target}")],
        Action::RepeatSingle => vec!["text:REPEAT:false".into(); 3],
    }
}

#[test]
fn home_action_matrix_through_source_event() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../tests/fixtures/mapping_e2e.json")).unwrap();
    let temp = std::env::temp_dir().join(format!("rh-mapping-{}", uuid::Uuid::new_v4()));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(temp.clone());
    let mut failures = Vec::new();
    for name in ["darwin", "windows"] {
        let mut passed = 0;
        for case in cases
            .iter()
            .filter(|case| case.platforms.iter().any(|n| n == name))
        {
            for &slot in &case.gestures {
                let result = std::panic::catch_unwind(|| {
                    let platform = MockPlatform {
                        name: if name == "windows" { "win32" } else { name },
                        ..MockPlatform::default()
                    };
                    let cfg = temp
                        .join(name)
                        .join(case.id.replace(':', "-"))
                        .join(format!("{slot:?}"));
                    let mut engine = RuntimeEngine::new(cfg, None);
                    engine
                        .set_dictionary(Arc::new(PinyinDictionary::parse("你\tni\t1\n").unwrap()));
                    engine.set_library(fixture(case, slot), &platform).unwrap();
                    let mut driver = Drive {
                        eng: &mut engine,
                        plat: &platform,
                        notes: Vec::new(),
                    };
                    driver.gesture(slot, 1000);
                    let expected = evidence(case, slot, &mut driver);
                    assert!(
                        !driver
                            .notes
                            .iter()
                            .any(|n| matches!(n, UiNotification::Toast { is_error: true, .. })),
                        "{:?}",
                        driver.notes
                    );
                    assert_eq!(*platform.calls.lock().unwrap(), expected);
                });
                if result.is_ok() {
                    println!("MAPPING PASS {name} {} {slot:?}", case.id);
                    passed += 1;
                } else {
                    println!("MAPPING FAIL {name} {} {slot:?}", case.id);
                    failures.push(format!("{name}/{}:{slot:?}", case.id));
                }
            }
        }
        println!("MAPPING TOTAL {name} {passed}");
    }
    assert!(
        failures.is_empty(),
        "mapping failures: {}",
        failures.join(", ")
    );
}

#[test]
fn home_mapping_rejects_incompatible_gesture_slots() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../tests/fixtures/mapping_e2e.json")).unwrap();
    for (id, slot) in [
        ("voice", GestureSlot::Double),
        ("voice", GestureSlot::Long),
        ("mouse:left", GestureSlot::Double),
        ("mouse:right", GestureSlot::Long),
        ("repeat_single", GestureSlot::Single),
        ("repeat_single", GestureSlot::Double),
    ] {
        let case = cases.iter().find(|case| case.id == id).unwrap();
        let library = fixture(case, slot);
        for name in ["darwin", "win32"] {
            assert!(
                library.validate(Some(name)).is_err(),
                "{name}/{id}/{slot:?}"
            );
        }
    }

    let mouse = cases.iter().find(|case| case.id == "mouse:middle").unwrap();
    let mut library = fixture(mouse, GestureSlot::Single);
    let button = &mut library
        .active_remote_mut()
        .unwrap()
        .active_profile_mut()
        .unwrap()
        .buttons[0];
    button.long_action = text("conflict");
    assert!(library.validate(Some("darwin")).is_err());
}

#[test]
fn home_mapping_resolves_foreground_layer_for_each_gesture() {
    use remotehub_core::model::AppLayer;

    let case = Case {
        id: "text".into(),
        platforms: vec!["darwin".into(), "windows".into()],
        gestures: vec![GestureSlot::Single, GestureSlot::Double, GestureSlot::Long],
        action: text("BASE"),
    };
    for (name, app_id) in [
        ("darwin", "org.remotehub.test"),
        ("win32", "exe:mapping-probe.exe"),
    ] {
        for &slot in &case.gestures {
            let mut library = fixture(&case, slot);
            let profile = library
                .active_remote_mut()
                .unwrap()
                .active_profile_mut()
                .unwrap();
            profile.app_layers.push(AppLayer {
                id: "test-layer".into(),
                app_id: app_id.into(),
                name: "测试覆盖".into(),
                enabled: true,
                overrides: BTreeMap::from([(
                    "test".into(),
                    BTreeMap::from([(slot, text("LAYER"))]),
                )]),
            });
            library.validate(Some(name)).unwrap();
            let mut eng = RuntimeEngine::new(
                std::env::temp_dir().join(format!("rh-layer-{}", uuid::Uuid::new_v4())),
                None,
            );
            // These cases are runtime-only (no profile cycle), so no config files are written.
            eng.library = library;
            let plat = MockPlatform {
                name,
                ..MockPlatform::default()
            };
            let mut drive = Drive {
                eng: &mut eng,
                plat: &plat,
                notes: Vec::new(),
            };
            drive
                .eng
                .update_foreground_app_with_platform(Some(app_id.into()), &plat);
            drive.gesture(slot, 1000);
            drive.eng.update_foreground_app_with_platform(None, &plat);
            drive.gesture(slot, 2000);
            assert_eq!(
                *plat.calls.lock().unwrap(),
                ["text:LAYER:false", "text:BASE:false"]
            );
        }
    }
}
