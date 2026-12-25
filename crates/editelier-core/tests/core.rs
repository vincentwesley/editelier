use editelier_core::*;

const FPS: FrameRate = FrameRate::FPS_29_97;

fn secs(s: i64) -> Tick {
    Tick(s * TICKS_PER_SECOND)
}

fn frames(n: i64) -> Tick {
    FPS.tick_of(n)
}

fn video(duration: Tick, vfr: bool) -> MediaMeta {
    MediaMeta {
        kind: MediaKind::Video,
        duration,
        fps: Some(FPS),
        is_vfr: vfr,
        has_audio: true,
    }
}

/// Session with a 29.97 project, two 60 s videos (ids 1, 2), one 120 s audio file (id 3).
fn session() -> Session {
    let mut s = Session::new(Project::new(Settings {
        fps: FPS,
        ..Settings::default()
    }));
    for (path, meta) in [
        ("a.mp4", video(secs(60), false)),
        ("b.mp4", video(secs(60), true)),
        (
            "m.wav",
            MediaMeta {
                kind: MediaKind::Audio,
                duration: secs(120),
                fps: None,
                is_vfr: false,
                has_audio: true,
            },
        ),
    ] {
        s.execute(&Command::AddMedia {
            path: path.into(),
            meta,
        })
        .unwrap();
    }
    s
}

fn insert(s: &mut Session, media: Id, a: i64, b: i64) -> Id {
    s.execute(&Command::InsertClip {
        media,
        source_in: frames(a),
        source_out: frames(b),
        index: None,
    })
    .unwrap()
    .unwrap()
}

/// xorshift64: deterministic "random" for property-ish tests without a dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

#[test]
fn frame_math_is_exact_at_ntsc_rates() {
    assert_eq!(FrameRate::FPS_29_97.frame_duration(), Tick(8_475_667_200));
    assert_eq!(FrameRate::FPS_59_94.frame_duration(), Tick(4_237_833_600));
    for rate in [
        FrameRate::FPS_29_97,
        FrameRate::FPS_59_94,
        FrameRate::FPS_23_976,
    ] {
        // 30000 frames at 29.97 is exactly 1001 s; likewise for the other NTSC rates.
        assert_eq!(rate.tick_of(rate.num), secs(rate.den));
        for n in [0, 1, 29, 30, 1799, 1800, 17982, 107_892, 1_000_000] {
            let t = rate.tick_of(n);
            assert_eq!(
                t,
                rate.frame_duration() * n,
                "frames are an exact multiple at {rate}"
            );
            assert_eq!(rate.frame_at(t), n);
            assert_eq!(rate.frame_at(t - Tick(1)), n - 1);
            assert_eq!(rate.snap(t + rate.frame_duration() - Tick(1)), t);
            assert_eq!(
                rate.snap_nearest(t + rate.frame_duration() / 2 - Tick(1)),
                t
            );
        }
    }
}

#[test]
fn trims_snap_to_frames_and_clamp_to_media() {
    let mut s = session();
    let id = insert(&mut s, 1, 0, 300);
    s.execute(&Command::TrimEnd {
        id,
        source_out: frames(100) + Tick(5),
        drag: None,
    })
    .unwrap();
    assert_eq!(s.project().timeline.main[0].source_out, frames(100));
    s.execute(&Command::TrimEnd {
        id,
        source_out: secs(500),
        drag: None,
    })
    .unwrap();
    assert_eq!(s.project().timeline.main[0].source_out, FPS.snap(secs(60)));
    s.execute(&Command::TrimStart {
        id,
        source_in: secs(-5),
        drag: None,
    })
    .unwrap();
    assert_eq!(s.project().timeline.main[0].source_in, Tick::ZERO);
    s.execute(&Command::TrimStart {
        id,
        source_in: secs(1000),
        drag: None,
    })
    .unwrap();
    assert_eq!(
        s.project().timeline.main[0].duration(),
        FPS.frame_duration()
    );
    // Trim out then back in restores the clip exactly.
    let before = s.project().timeline.main.clone();
    s.execute(&Command::TrimEnd {
        id,
        source_out: frames(10),
        drag: None,
    })
    .unwrap();
    s.execute(&Command::TrimEnd {
        id,
        source_out: before[0].source_out,
        drag: None,
    })
    .unwrap();
    assert_eq!(s.project().timeline.main, before);
}

#[test]
fn random_splits_then_joins_round_trip() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..50 {
        let mut s = session();
        insert(&mut s, 1, 0, 900);
        insert(&mut s, 2, 30, 600);
        let original = s.project().timeline.main.clone();
        let total = s.project().duration();
        for _ in 0..20 {
            let at = Tick(rng.next(total.0 as u64) as i64);
            let _ = s.execute(&Command::Split { at }); // a split on an existing cut is refused
        }
        assert_eq!(
            s.project().duration(),
            total,
            "splitting never changes duration"
        );
        let mut i = 0;
        while i + 1 < s.project().timeline.main.len() {
            let id = s.project().timeline.main[i].id;
            if s.execute(&Command::Join { id }).is_err() {
                i += 1;
            }
        }
        assert_eq!(s.project().timeline.main, original);
    }
}

#[test]
fn join_refuses_non_contiguous_clips() {
    let mut s = session();
    let a = insert(&mut s, 1, 0, 100);
    insert(&mut s, 1, 101, 200);
    assert!(s.execute(&Command::Join { id: a }).is_err());
}

#[test]
fn ripple_delete_closes_the_gap() {
    let mut s = session();
    insert(&mut s, 1, 0, 100);
    let mid = insert(&mut s, 2, 0, 45);
    let last = insert(&mut s, 1, 200, 260);
    s.execute(&Command::RippleDelete { id: mid }).unwrap();
    let p = s.project();
    let (_, start, c) = p.clip_at(frames(100)).unwrap();
    assert_eq!((start, c.id), (frames(100), last));
    assert_eq!(p.duration(), frames(160));
}

#[test]
fn undo_all_and_redo_all_are_byte_exact() {
    let mut s = Session::new((**session().project()).clone()); // media in, empty history
    let initial = to_json(s.project());
    let mut rng = Rng(42);
    let mut applied = 0;
    for step in 0..500 {
        let p = s.project().clone();
        let main_id = |r: &mut Rng| {
            p.timeline
                .main
                .get(r.next(p.timeline.main.len() as u64) as usize)
                .map_or(999, |c| c.id)
        };
        let title_id = |r: &mut Rng| {
            let v = p.titles();
            v.get(r.next(v.len() as u64) as usize).map_or(999, |c| c.id)
        };
        let music_id = |r: &mut Rng| {
            let v = p.music();
            v.get(r.next(v.len() as u64) as usize).map_or(999, |c| c.id)
        };
        let t = |r: &mut Rng| frames(r.next(2000) as i64);
        let cmd = match rng.next(15) {
            0 | 1 => Command::InsertClip {
                media: 1 + rng.next(2),
                source_in: t(&mut rng),
                source_out: t(&mut rng),
                index: None,
            },
            2 => Command::TrimStart {
                id: main_id(&mut rng),
                source_in: t(&mut rng),
                drag: Some(step / 3),
            },
            3 => Command::TrimEnd {
                id: main_id(&mut rng),
                source_out: t(&mut rng),
                drag: None,
            },
            4 => Command::Split {
                at: Tick(rng.next(p.duration().0.max(1) as u64) as i64),
            },
            5 => Command::Join {
                id: main_id(&mut rng),
            },
            6 => Command::RippleDelete {
                id: main_id(&mut rng),
            },
            7 => Command::MoveClip {
                id: main_id(&mut rng),
                index: rng.next(4) as usize,
            },
            8 => Command::AddTitle {
                start: t(&mut rng),
                duration: t(&mut rng),
                text: format!("t{step}"),
                style: None,
                position: None,
            },
            9 => Command::EditTitle {
                id: title_id(&mut rng),
                start: None,
                duration: None,
                text: Some("edited".into()),
                style: None,
                position: Some([0.25, 0.75]),
            },
            10 => Command::AddMusic {
                media: 3,
                start: t(&mut rng),
                source_in: t(&mut rng),
                source_out: t(&mut rng),
            },
            12 => Command::SetGrade {
                clips: vec![main_id(&mut rng)],
                grade: Grade {
                    look: Some(Library::builtin().looks()[rng.next(12) as usize].id.clone()),
                    strength: rng.next(16) as f32 / 10.0,
                    ..Grade::default()
                },
                parts: [GradeParts::All, GradeParts::Look][rng.next(2) as usize],
                drag: Some(step / 3),
            },
            13 => Command::SetProjectGrade {
                grade: (rng.next(2) == 0).then_some(Grade {
                    fix: Fix {
                        exposure: 0.5,
                        ..Fix::default()
                    },
                    ..Grade::default()
                }),
                drag: None,
            },
            14 => Command::ApplyGradeToAll {
                from: main_id(&mut rng),
            },
            _ => Command::SetMusicGain {
                id: music_id(&mut rng),
                gain_db: -6.5,
                fade_in: frames(5),
                fade_out: frames(5),
                drag: None,
            },
        };
        let before = to_json(s.project());
        match s.execute(&cmd) {
            Ok(_) => applied += 1,
            Err(_) => assert_eq!(
                to_json(s.project()),
                before,
                "a refused command changes nothing"
            ),
        }
    }
    assert!(applied > 100);
    let fin = to_json(s.project());
    while s.undo().is_some() {}
    assert_eq!(to_json(s.project()), initial);
    while s.redo().is_some() {}
    assert_eq!(to_json(s.project()), fin);
}

#[test]
fn trims_from_one_drag_coalesce_into_one_undo() {
    let mut s = session();
    let id = insert(&mut s, 1, 0, 300);
    let before = s.project().clone();
    for f in [290, 280, 270, 260] {
        s.execute(&Command::TrimEnd {
            id,
            source_out: frames(f),
            drag: Some(7),
        })
        .unwrap();
    }
    s.execute(&Command::TrimEnd {
        id,
        source_out: frames(250),
        drag: Some(8),
    })
    .unwrap();
    assert_eq!(s.undo(), Some("trim_end"));
    assert_eq!(s.project().timeline.main[0].source_out, frames(260));
    s.undo();
    assert_eq!(**s.project(), *before);
    assert_eq!(s.undo_label(), Some("insert_clip"));
}

#[test]
fn layers_map_to_source_time() {
    let mut s = session();
    insert(&mut s, 1, 10, 40); // CFR, timeline 0..30
    insert(&mut s, 2, 0, 30); // VFR, timeline 30..60
    let title = s
        .execute(&Command::AddTitle {
            start: frames(0),
            duration: frames(15),
            text: "Hi".into(),
            style: None,
            position: None,
        })
        .unwrap()
        .unwrap();
    let music = s
        .execute(&Command::AddMusic {
            media: 3,
            start: frames(0),
            source_in: frames(0),
            source_out: frames(60),
        })
        .unwrap()
        .unwrap();
    s.execute(&Command::SetMusicGain {
        id: music,
        gain_db: -3.0,
        fade_in: frames(10),
        fade_out: Tick::ZERO,
        drag: None,
    })
    .unwrap();
    let p = s.project();

    // Mid-frame time maps to the start of that timeline frame, then into the source.
    let layers = p.layers_at(frames(5) + Tick(1000));
    assert_eq!(
        layers[0],
        Layer::Video {
            clip: p.timeline.main[0].id,
            media: 1,
            source_time: frames(15),
            xf: Xf::IDENTITY,
            opacity: 1.0,
        }
    );
    assert!(matches!(&layers[1], Layer::Title { title: t, .. } if t.id == title));
    // Main clip sound, then the music at -3 dB, half way up its fade-in.
    assert!(matches!(
        layers[2],
        Layer::Audio {
            strip: None,
            gain: 1.0,
            ..
        }
    ));
    let Layer::Audio {
        clip,
        media,
        source_time,
        gain,
        ..
    } = layers[3]
    else {
        panic!("music layer")
    };
    assert_eq!((clip, media, source_time), (music, 3, frames(5)));
    assert!((gain - 0.5 * 10f32.powf(-3.0 / 20.0)).abs() < 1e-6);

    // VFR media gets the raw source time (the media layer picks the latest frame <= it).
    let layers = p.layers_at(frames(31));
    assert_eq!(
        layers[0],
        Layer::Video {
            clip: p.timeline.main[1].id,
            media: 2,
            source_time: frames(1),
            xf: Xf::IDENTITY,
            opacity: 1.0,
        }
    );
    assert_eq!(
        layers.len(),
        3,
        "title ended at frame 15; main sound + music"
    );
    assert!(p.layers_at(frames(60)).is_empty());
    assert_eq!(p.duration(), frames(60));
}

#[test]
fn bad_input_is_refused() {
    let mut s = session();
    let id = insert(&mut s, 1, 0, 30);
    assert_eq!(
        s.execute(&Command::RippleDelete { id: 999 }),
        Err(Error::NotFound(999))
    );
    assert!(
        s.execute(&Command::InsertClip {
            media: 3,
            source_in: Tick::ZERO,
            source_out: secs(1),
            index: None
        })
        .is_err()
    );
    assert!(
        s.execute(&Command::InsertClip {
            media: 1,
            source_in: secs(70),
            source_out: secs(80),
            index: None
        })
        .is_err()
    );
    assert!(s.execute(&Command::Split { at: Tick::ZERO }).is_err());
    assert!(s.execute(&Command::MoveClip { id, index: 1 }).is_err());
    let m = s
        .execute(&Command::AddMusic {
            media: 3,
            start: Tick::ZERO,
            source_in: Tick::ZERO,
            source_out: secs(1),
        })
        .unwrap()
        .unwrap();
    assert!(
        s.execute(&Command::SetMusicGain {
            id: m,
            gain_db: f32::NAN,
            fade_in: Tick::ZERO,
            fade_out: Tick::ZERO,
            drag: None,
        })
        .is_err()
    );
    assert!(
        s.execute(&Command::SetMusicGain {
            id: m,
            gain_db: 0.0,
            fade_in: secs(2),
            fade_out: Tick(1),
            drag: None,
        })
        .is_err()
    );
    let unknown = serde_json::from_str::<Command>(r#"{"cmd":"format_disk"}"#);
    assert!(unknown.is_err());
    let extra = serde_json::from_str::<Command>(r#"{"cmd":"join","id":1,"evil":true}"#);
    assert!(extra.is_err());
}

#[test]
fn commands_and_projects_round_trip_through_json() {
    let cmd = Command::TrimEnd {
        id: 4,
        source_out: frames(12),
        drag: Some(1),
    };
    let json = serde_json::to_string(&cmd).unwrap();
    assert!(json.starts_with(r#"{"cmd":"trim_end""#));
    assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), cmd);
    let minimal: Command =
        serde_json::from_str(r#"{"cmd":"edit_title","id":3,"text":"x"}"#).unwrap();
    assert_eq!(minimal.name(), "edit_title");

    let mut s = session();
    insert(&mut s, 1, 0, 90);
    s.execute(&Command::AddTitle {
        start: frames(3),
        duration: frames(30),
        text: "Ünïcode \"q\"".into(),
        style: None,
        position: Some([0.1, 0.9]),
    })
    .unwrap();
    let m = s
        .execute(&Command::AddMusic {
            media: 3,
            start: frames(2),
            source_in: frames(0),
            source_out: frames(40),
        })
        .unwrap()
        .unwrap();
    s.execute(&Command::SetMusicGain {
        id: m,
        gain_db: -12.3,
        fade_in: frames(4),
        fade_out: frames(6),
        drag: None,
    })
    .unwrap();
    let json = to_json(s.project());
    assert!(json.contains("\"version\": 6"));
    let back = from_json(&json).unwrap();
    assert_eq!(back, **s.project());
    assert_eq!(to_json(&back), json);
}

#[test]
fn project_load_rejects_future_and_broken_files() {
    let json = to_json(&Project::new(Settings::default()));
    let future = json.replace("\"version\": 6", "\"version\": 7");
    assert_eq!(
        from_json(&future),
        Err(Error::UnsupportedVersion {
            found: 7,
            supported: FORMAT_VERSION
        })
    );
    assert!(
        from_json(&future)
            .unwrap_err()
            .to_string()
            .contains("version 7")
    );
    assert!(matches!(
        from_json(&json.replace("\"version\": 6,", "")),
        Err(Error::Json(_))
    ));
    assert!(matches!(from_json("not json"), Err(Error::Json(_))));
    // Ids already in the file are never handed out again.
    let mut s = session();
    let id = insert(&mut s, 1, 0, 30);
    let stale = to_json(s.project()).replace(&format!("\"next_id\": {}", id + 1), "\"next_id\": 1");
    assert!(from_json(&stale).unwrap().next_id > id);
}

#[test]
fn split_title_and_music_rename_and_canvas() {
    let mut s = session();
    let t = s
        .execute(&Command::AddTitle {
            start: frames(10),
            duration: frames(30),
            text: "Hi".into(),
            style: None,
            position: None,
        })
        .unwrap()
        .unwrap();
    let r = s
        .execute(&Command::SplitTitle {
            id: t,
            at: frames(25),
        })
        .unwrap()
        .unwrap();
    let titles = s.project().titles();
    assert_eq!(
        (titles[0].start, titles[0].duration),
        (frames(10), frames(15))
    );
    assert_eq!(
        (titles[1].id, titles[1].start, titles[1].duration),
        (r, frames(25), frames(15))
    );
    assert!(
        s.execute(&Command::SplitTitle {
            id: t,
            at: frames(10)
        })
        .is_err()
    );

    let m = s
        .execute(&Command::AddMusic {
            media: 3,
            start: frames(30),
            source_in: frames(0),
            source_out: frames(300),
        })
        .unwrap()
        .unwrap();
    s.execute(&Command::SetMusicGain {
        id: m,
        gain_db: -6.0,
        fade_in: frames(20),
        fade_out: frames(20),
        drag: None,
    })
    .unwrap();
    s.execute(&Command::SplitMusic {
        id: m,
        at: frames(130),
    })
    .unwrap();
    let music = s.project().music();
    assert_eq!(
        (music[0].source_out, music[0].fade_in, music[0].fade_out),
        (frames(100), frames(20), Tick::ZERO)
    );
    assert_eq!(
        (
            music[1].start,
            music[1].source_in,
            music[1].fade_in,
            music[1].fade_out
        ),
        (frames(130), frames(100), Tick::ZERO, frames(20))
    );

    s.execute(&Command::Rename {
        name: "  Trip  ".into(),
    })
    .unwrap();
    assert_eq!(s.project().info.name, "Trip");
    assert!(s.execute(&Command::Rename { name: " ".into() }).is_err());
    s.execute(&Command::SetCanvas {
        aspect: "9:16".into(),
        width: 1080,
        height: 1920,
    })
    .unwrap();
    assert_eq!(s.project().settings.width, 1080);
    assert_eq!(s.project().info.aspect, "9:16");
    assert!(
        s.execute(&Command::SetCanvas {
            aspect: "x".into(),
            width: 1081,
            height: 2
        })
        .is_err()
    );
    s.undo();
    assert_eq!(s.project().settings.width, 1920);
}

/// A file written by M1 (format 1): no grades anywhere.
const V1_FILE: &str = r#"{
  "version": 1,
  "info": { "name": "Old", "aspect": "16:9", "export_preset": "youtube-1080", "keymap": "editelier" },
  "settings": { "width": 1920, "height": 1080, "fps": { "num": 30, "den": 1 }, "sample_rate": 48000 },
  "media": [{ "id": 1, "path": "a.mp4", "meta": { "kind": "video", "duration": 7056000000000, "fps": { "num": 30, "den": 1 }, "is_vfr": false, "has_audio": true } }],
  "timeline": { "main": [{ "id": 2, "media": 1, "source_in": 0, "source_out": 705600000000 }], "titles": [], "music": [] },
  "next_id": 3
}"#;

#[test]
fn v1_projects_load_with_neutral_grades_and_resave_as_v3() {
    let p = from_json(V1_FILE).unwrap();
    assert_eq!(p.timeline.main[0].grade, Grade::default());
    assert_eq!(p.timeline.project_grade, None);
    let lib = Library::builtin();
    let r = p.resolved_grade(2, lib).unwrap();
    assert_eq!((r.look, r.film), (LookParams::default(), Film::default()));
    assert_eq!(p.resolved_grade(99, lib), None);
    let json = to_json(&p);
    assert!(json.contains("\"version\": 6") && json.contains("\"skin_protect\": 0.7"));
    assert_eq!(from_json(&json).unwrap(), p);
}

#[test]
fn grade_commands_project_fallback_and_strength_drag() {
    let mut s = session();
    let (a, b) = (insert(&mut s, 1, 0, 30), insert(&mut s, 1, 30, 60));
    let lib = Library::builtin();
    let look = |id: &str, strength: f32| Grade {
        look: Some(id.into()),
        strength,
        ..Grade::default()
    };
    // Project look reaches clips that have no look of their own.
    s.execute(&Command::SetProjectGrade {
        grade: Some(look("silver", 1.0)),
        drag: None,
    })
    .unwrap();
    let silver = &lib.get("silver").unwrap().params;
    assert_eq!(s.project().resolved_grade(a, lib).unwrap().look, *silver);
    // A clip with its own fix no longer follows the project.
    let warm = Grade {
        fix: Fix {
            temp: 0.3,
            ..Fix::default()
        },
        ..Grade::default()
    };
    s.execute(&Command::SetGrade {
        clips: vec![a],
        grade: warm.clone(),
        parts: GradeParts::Fix,
        drag: None,
    })
    .unwrap();
    let r = s.project().resolved_grade(a, lib).unwrap();
    assert_eq!((r.fix.temp, r.look), (0.3, LookParams::default()));
    assert_eq!(s.project().resolved_grade(b, lib).unwrap().look, *silver);
    // One strength drag is one undo step.
    let before = s.project().clone();
    for k in 0..=15 {
        s.execute(&Command::SetGrade {
            clips: vec![a, b],
            grade: look("golden-hour", k as f32 / 10.0),
            parts: GradeParts::Look,
            drag: Some(5),
        })
        .unwrap();
    }
    let g = &s.project().timeline.main[0].grade;
    assert_eq!(
        (g.strength, g.fix.temp),
        (1.5, 0.3),
        "parts=look keeps the fix"
    );
    assert_eq!(s.undo(), Some("set_grade"));
    assert_eq!(**s.project(), *before);
    s.redo();
    s.execute(&Command::ApplyGradeToAll { from: a }).unwrap();
    assert_eq!(
        s.project().timeline.main[1].grade,
        s.project().timeline.main[0].grade
    );
    // Bad grades and ids are refused; JSON uses the registry names.
    for bad in [
        look("no-such-look", 1.0),
        look("silver", 1.6),
        Grade {
            skin_protect: f32::NAN,
            ..Grade::default()
        },
    ] {
        let cmd = Command::SetGrade {
            clips: vec![a],
            grade: bad,
            parts: GradeParts::All,
            drag: None,
        };
        assert!(s.execute(&cmd).is_err());
    }
    assert_eq!(
        s.execute(&Command::ApplyGradeToAll { from: 999 }),
        Err(Error::NotFound(999))
    );
    let cmd: Command = serde_json::from_str(
        r#"{"cmd":"set_grade","clips":[2],"grade":{"look":"natural","strength":0.5}}"#,
    )
    .unwrap();
    assert_eq!(cmd.name(), "set_grade");
    assert!(
        serde_json::from_str::<Command>(r#"{"cmd":"set_project_grade","grade":{"evil":1}}"#)
            .is_err()
    );
}

#[test]
fn v4_projects_load_with_neutral_wheels_curves_and_luts() {
    let v4 = V1_FILE.replace("\"version\": 1", "\"version\": 4");
    let p = from_json(&v4).unwrap();
    let g = &p.timeline.main[0].grade;
    assert_eq!(
        (*g.wheels, &*g.curves, &g.lut),
        (Wheels::default(), &Curves::default(), &None)
    );
    assert_eq!(p.media[0].input_lut, None);
    let json = to_json(&p);
    assert!(json.contains("\"version\": 6"));
    assert!(!json.contains("wheels") && !json.contains("curves") && !json.contains("input_lut"));
    assert_eq!(from_json(&json).unwrap(), p);
}

#[test]
fn hostile_project_files_are_refused_not_clamped() {
    let ok = to_json(&from_json(V1_FILE).unwrap());
    assert!(from_json(&ok).is_ok());
    let grade = "\"skin_protect\": 0.7";
    let bad = [
        // Unsorted curve points, too many points, a wheel out of range.
        ok.replace(
            grade,
            &format!("{grade}, \"curves\": {{\"luma\": {{\"points\": [[0.6, 0.5], [0.2, 0.1]]}}}}"),
        ),
        ok.replace(
            grade,
            &format!(
                "{grade}, \"curves\": {{\"r\": {{\"points\": [{}]}}}}",
                vec!["[0.5, 0.5]"; 40].join(",")
            ),
        ),
        ok.replace(
            grade,
            &format!("{grade}, \"wheels\": {{\"gain\": [9, 0, 0]}}"),
        ),
        ok.replace(
            grade,
            &format!(
                "{grade}, \"lut\": {{\"file\": {{\"hash\": \"..\\\\evil\", \"name\": \"x\"}}}}"
            ),
        ),
        ok.replace(grade, "\"skin_protect\": 7"),
        // Framing is re-checked on load too.
        ok.replace(
            grade,
            &format!("{grade} }}, \"framing\": {{\"crop\": [0.9, 0.9, 0.5, 0.5]"),
        ),
        // Input LUT on media.
        ok.replace(
            "\"path\": \"a.mp4\",",
            "\"path\": \"a.mp4\", \"input_lut\": {\"hash\": \"x\", \"name\": \"y\"},",
        ),
    ];
    for (i, f) in bad.iter().enumerate() {
        assert_ne!(f, &ok, "case {i} edits the file");
        assert!(matches!(from_json(f), Err(Error::Invalid(_))), "case {i}");
    }
}

#[test]
fn grade_parts_wheels_curves_lut_are_undoable_and_copy_alone() {
    let mut s = session();
    let a = insert(&mut s, 1, 0, 30);
    let mut src = Grade {
        look: Some("silver".into()),
        wheels: Box::new(Wheels {
            lift: wheel_rgb(0.1, -0.1, 0.02),
            ..Wheels::default()
        }),
        lut: Some(Box::new(GradeLut {
            file: LutRef {
                hash: "0f".repeat(32),
                name: "Print".into(),
            },
            strength: 0.5,
        })),
        ..Grade::default()
    };
    src.curves.luma.points = vec![[0.0, 0.05], [0.5, 0.55], [1.0, 0.95]];
    for (parts, check) in [
        (GradeParts::Wheels, 0),
        (GradeParts::Curves, 1),
        (GradeParts::Lut, 2),
    ] {
        let before = s.project().clone();
        s.execute(&Command::SetGrade {
            clips: vec![a],
            grade: src.clone(),
            parts,
            drag: None,
        })
        .unwrap();
        let g = &s.project().timeline.main[0].grade;
        assert_eq!(g.look, None, "only {parts:?} copied");
        match check {
            0 => assert_eq!(g.wheels, src.wheels),
            1 => assert_eq!(g.curves, src.curves),
            _ => assert_eq!(g.lut, src.lut),
        }
        assert_eq!(s.undo(), Some("set_grade"));
        assert_eq!(**s.project(), *before);
    }
    let cmd: Command = serde_json::from_str(
        r#"{"cmd":"set_grade","clips":[2],"grade":{"wheels":{"gamma":[0.1,0.1,0.1]}},"parts":"wheels"}"#,
    )
    .unwrap();
    assert!(matches!(
        cmd,
        Command::SetGrade {
            parts: GradeParts::Wheels,
            ..
        }
    ));
    src.curves.hue_hue.points = vec![[400.0, 0.0]];
    let cmd = Command::SetGrade {
        clips: vec![a],
        grade: src,
        parts: GradeParts::Curves,
        drag: None,
    };
    assert!(
        s.execute(&cmd).is_err(),
        "hostile curve refused by the command"
    );
}

#[test]
fn apple_log_flag_is_undoable_video_only_and_absent_by_default() {
    let mut s = session();
    assert!(
        !to_json(s.project()).contains("apple_log"),
        "false is not written"
    );
    s.execute(&Command::SetAppleLog { media: 1, on: true })
        .unwrap();
    assert!(s.project().media(1).unwrap().apple_log);
    let json = to_json(s.project());
    assert!(json.contains("\"apple_log\": true"));
    assert_eq!(from_json(&json).unwrap(), **s.project());
    assert_eq!(s.undo(), Some("set_apple_log"));
    assert!(!s.project().media(1).unwrap().apple_log);
    assert!(
        s.execute(&Command::SetAppleLog { media: 3, on: true })
            .is_err()
    );
    assert!(
        s.execute(&Command::SetAppleLog {
            media: 99,
            on: true
        })
        .is_err()
    );
}

/// A-IMPORT-04 model: a v3 file (no framing) loads unchanged and resaves as v4; crop,
/// straighten and pan/zoom are one undoable, validated command on main and free-track stills,
/// saved only when set.
#[test]
fn v3_projects_load_and_still_framing_is_undoable() {
    let mut s = session();
    let photo = s
        .execute(&Command::AddMedia {
            path: "p.jpg".into(),
            meta: MediaMeta {
                kind: MediaKind::Image,
                duration: secs(5),
                fps: None,
                is_vfr: false,
                has_audio: false,
            },
        })
        .unwrap()
        .unwrap();
    let main = insert(&mut s, photo, 0, 150);
    let track = s
        .execute(&Command::AddTrack {
            kind: TrackKind::Video,
            name: None,
            index: None,
        })
        .unwrap()
        .unwrap();
    let item = s
        .execute(&Command::AddItem {
            track,
            at: Place::Abs(Tick::ZERO),
            item: NewItem::Media {
                media: photo,
                source_in: Tick::ZERO,
                source_out: secs(5),
            },
        })
        .unwrap()
        .unwrap();
    let v3 = to_json(s.project()).replace("\"version\": 6", "\"version\": 3");
    assert!(!v3.contains("framing"));
    assert_eq!(from_json(&v3).unwrap(), **s.project());

    let framing = Framing {
        crop: [0.1, 0.1, 0.8, 0.8],
        aspect: Aspect::Portrait,
        angle: 3.5,
        pan: Some(PanZoom {
            from: FULL,
            to: [0.25, 0.25, 0.5, 0.5],
            ease: Ease::InOut,
        }),
    };
    for id in [main, item] {
        for d in [1.0, 2.0] {
            s.execute(&Command::SetFraming {
                id,
                framing: Framing {
                    angle: d,
                    ..framing
                },
                drag: Some(id),
            })
            .unwrap();
        }
        s.execute(&Command::SetFraming {
            id,
            framing,
            drag: Some(id),
        })
        .unwrap();
        assert_eq!(s.project().clip(id).unwrap().framing, framing);
    }
    assert_eq!(s.undo_label(), Some("set_framing"));
    // Pan/zoom progress runs 0..1 over the clip's frames.
    let p = s.project();
    assert_eq!(p.framing_at(main, Tick::ZERO), Some((framing, 0.0)));
    let u = p.framing_at(main, frames(149)).unwrap().1;
    assert!((u - 1.0).abs() < 1e-6, "{u}");
    let json = to_json(p);
    assert!(json.contains("\"version\": 6") && json.contains("\"aspect\": \"4:5\""));
    assert_eq!(from_json(&json).unwrap(), **p);

    // One drag = one undo step; undo back to the whole picture (and nothing saved).
    s.undo();
    assert_eq!(s.project().clip(item).unwrap().framing, Framing::default());
    s.undo();
    assert!(s.project().framing_at(main, Tick::ZERO).is_none());
    assert!(!to_json(s.project()).contains("framing"));

    for bad in [
        Framing {
            angle: 60.0,
            ..framing
        },
        Framing {
            crop: [0.5, 0.5, 0.6, 0.2],
            ..framing
        },
    ] {
        assert!(matches!(
            s.execute(&Command::SetFraming {
                id: main,
                framing: bad,
                drag: None,
            }),
            Err(Error::Invalid(_))
        ));
    }
    assert!(
        serde_json::from_str::<Command>(
            r#"{"cmd":"set_framing","id":1,"framing":{"angle":1e40},"drag":null}"#
        )
        .map_or(true, |c| c.apply(&mut (**s.project()).clone()).is_err())
    );
}

/// Security review 2026-12: a hostile project file can't set what no command can (a zero speed
/// panicked on the first length query; a huge canvas or gain reached the GPU and the speakers).
#[test]
fn project_load_refuses_values_no_command_can_set() {
    use serde_json::json;
    let mut s = session();
    insert(&mut s, 1, 0, 30);
    insert(&mut s, 2, 0, 30);
    s.execute(&Command::AddMusic {
        media: 3,
        start: frames(0),
        source_in: frames(0),
        source_out: frames(40),
    })
    .unwrap();
    let good: serde_json::Value = serde_json::from_str(&to_json(s.project())).unwrap();
    assert!(from_json(&good.to_string()).is_ok());
    let music = good["timeline"]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .position(|t| t["kind"] == "audio")
        .unwrap();
    let m = format!("/timeline/tracks/{music}/items/0/body/audio");
    let speed = |n: u32, d: u32| json!({"num": n, "den": d, "keep_pitch": true});
    let bad = [
        ("/timeline/main/0/speed".to_string(), speed(0, 1)),
        ("/timeline/main/0/speed".to_string(), speed(1, 0)),
        ("/timeline/main/0/speed".to_string(), speed(1000, 1)),
        (format!("{m}/speed"), speed(0, 7)),
        ("/settings/width".to_string(), json!(4_000_000_000u32)),
        ("/settings/height".to_string(), json!(0)),
        ("/settings/fps".to_string(), json!({"num": 0, "den": 0})),
        (
            "/settings/fps".to_string(),
            json!({"num": 1_000_000, "den": 1}),
        ),
        (format!("{m}/gain_db"), json!(1e30)),
        ("/timeline/master_gain_db".to_string(), json!(500.0)),
        (
            "/timeline/main_mix".to_string(),
            json!({"gain_db": 0.0, "pan": 9.0}),
        ),
        (
            "/timeline/main/0/anim".to_string(),
            json!({"volume": {"keys": [{"t": 0, "v": 1e9}]}}),
        ),
        (
            "/timeline/main/0/out".to_string(),
            json!({"kind": "dissolve", "duration": -5}),
        ),
        ("/next_id".to_string(), json!(u64::MAX)),
        ("/settings/width".to_string(), json!(100_000)),
    ];
    for (ptr, v) in bad {
        let mut j = good.clone();
        let (parent, key) = ptr.rsplit_once('/').unwrap();
        j.pointer_mut(parent)
            .and_then(|p| p.as_object_mut())
            .unwrap_or_else(|| panic!("{ptr}"))
            .insert(key.into(), v.clone());
        let r = std::panic::catch_unwind(|| from_json(&j.to_string()));
        assert!(matches!(r, Ok(Err(_))), "{ptr} = {v} must be refused");
    }
    // Pre-v3 lanes are checked after migrating onto tracks.
    let v2 = json!({
        "version": 2,
        "settings": good["settings"],
        "media": good["media"],
        "timeline": {"main": [], "music": [{"id": 9, "media": 3, "start": 0, "source_in": 0,
            "source_out": 1000, "gain_db": f32::MAX, "fade_in": 0, "fade_out": 0}]},
        "next_id": 10
    });
    assert!(from_json(&v2.to_string()).is_err());
    let style = json!({"font": "Inter", "size": 48.0, "color": [255, 255, 255, 255]});
    let title = |text: String| {
        json!({"version": 2, "settings": good["settings"], "media": [], "next_id": 10,
            "timeline": {"main": [], "titles": [{"id": 9, "start": 0, "duration": 1000000000,
            "text": text, "style": style, "position": [0.5, 0.5]}]}})
        .to_string()
    };
    assert!(from_json(&title("Hi".into())).is_ok());
    assert!(from_json(&title("x".repeat(501))).is_err());
}

/// Project files are hostile: random edits of a real one either fail to load or load into a
/// project whose queries (length, layers, titles, sound) never panic.
#[test]
fn project_mini_fuzz_never_panics() {
    let mut s = session();
    insert(&mut s, 1, 0, 30);
    insert(&mut s, 2, 5, 60);
    s.execute(&Command::AddMusic {
        media: 3,
        start: frames(3),
        source_in: frames(0),
        source_out: frames(40),
    })
    .unwrap();
    s.execute(&Command::AddTitle {
        start: frames(2),
        duration: frames(20),
        text: "Hi".into(),
        style: None,
        position: None,
    })
    .unwrap();
    let base = to_json(s.project()).into_bytes();
    let alphabet = b"{}[]\":,0123456789.-eE ";
    let mut rng = Rng(0xF1E5);
    let mut loaded = 0;
    for _ in 0..3_000 {
        let mut b = base.clone();
        for _ in 0..1 + rng.next(3) {
            let at = rng.next(b.len() as u64 + 1) as usize;
            match rng.next(3) {
                0 if at < b.len() => {
                    b[at] = alphabet[rng.next(alphabet.len() as u64) as usize];
                }
                1 => b.insert(at, alphabet[rng.next(alphabet.len() as u64) as usize]),
                _ if at < b.len() => {
                    b.remove(at);
                }
                _ => {}
            }
        }
        let Ok(text) = std::str::from_utf8(&b) else {
            continue;
        };
        if let Ok(p) = from_json(text) {
            loaded += 1;
            let end = p.duration();
            for t in [Tick::ZERO, frames(10), end, Tick::MAX] {
                let _ = p.layers_at(t);
            }
            let _ = (p.titles(), p.music());
        }
    }
    assert!(loaded > 0, "some edits keep the file valid");
}
