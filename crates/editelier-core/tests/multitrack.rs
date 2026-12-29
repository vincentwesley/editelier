//! Format v3 (D26, R07): free tracks + anchors, keyframes, transitions, speed, mixer, migration.

use editelier_core::*;

const FPS: FrameRate = FrameRate::FPS_30;

fn f(n: i64) -> Tick {
    FPS.tick_of(n)
}

fn meta(kind: MediaKind, secs: i64, has_audio: bool) -> MediaMeta {
    MediaMeta {
        kind,
        duration: Tick(secs * TICKS_PER_SECOND),
        fps: (kind == MediaKind::Video).then_some(FPS),
        is_vfr: false,
        has_audio,
    }
}

/// 30 fps project: media 1 = video with sound, 2 = silent video, 3 = audio (all 60 s+).
fn session() -> Session {
    let mut s = Session::new(Project::new(Settings {
        fps: FPS,
        ..Settings::default()
    }));
    for (path, meta) in [
        ("a.mp4", meta(MediaKind::Video, 60, true)),
        ("b.mp4", meta(MediaKind::Video, 60, false)),
        ("m.wav", meta(MediaKind::Audio, 120, true)),
    ] {
        s.execute(&Command::AddMedia {
            path: path.into(),
            meta,
        })
        .unwrap();
    }
    s
}

fn ok(s: &mut Session, c: Command) -> Option<Id> {
    s.execute(&c).unwrap()
}

fn insert(s: &mut Session, media: Id, a: i64, b: i64) -> Id {
    ok(
        s,
        Command::InsertClip {
            media,
            source_in: f(a),
            source_out: f(b),
            index: None,
        },
    )
    .unwrap()
}

fn track(s: &mut Session, kind: TrackKind) -> Id {
    ok(
        s,
        Command::AddTrack {
            kind,
            name: None,
            index: None,
        },
    )
    .unwrap()
}

fn item(s: &mut Session, track: Id, at: Place, media: Id, a: i64, b: i64) -> Id {
    ok(
        s,
        Command::AddItem {
            track,
            at,
            item: NewItem::Media {
                media,
                source_in: f(a),
                source_out: f(b),
            },
        },
    )
    .unwrap()
}

fn start(p: &Project, id: Id) -> Option<Tick> {
    p.items().find(|(_, _, i)| i.id() == id).map(|(_, s, _)| s)
}

fn video(l: &Layer) -> (Id, Tick) {
    match l {
        Layer::Video {
            clip, source_time, ..
        } => (*clip, *source_time),
        other => panic!("not a video layer: {other:?}"),
    }
}

#[test]
fn anchored_items_follow_ripple_edits_and_absolute_items_never_move() {
    let mut s = session();
    let c1 = insert(&mut s, 2, 0, 30);
    let c2 = insert(&mut s, 2, 100, 140);
    let c3 = insert(&mut s, 2, 200, 260);
    let v2 = track(&mut s, TrackKind::Video);
    let anchored = item(
        &mut s,
        v2,
        Place::Anchor {
            clip: c3,
            offset: f(5),
        },
        2,
        300,
        310,
    );
    let free = item(&mut s, v2, Place::Abs(f(10)), 2, 400, 410);
    assert_eq!(start(s.project(), anchored), Some(f(75)));

    ok(&mut s, Command::RippleDelete { id: c2 });
    assert_eq!(start(s.project(), anchored), Some(f(35)), "moved by -40");
    assert_eq!(start(s.project(), free), Some(f(10)), "absolute stays");
    s.undo();

    // Trimming an earlier clip ripples the anchor too; moving the anchor clip carries it.
    ok(
        &mut s,
        Command::TrimEnd {
            id: c1,
            source_out: f(20),
            drag: None,
        },
    );
    assert_eq!(start(s.project(), anchored), Some(f(65)));
    ok(&mut s, Command::MoveClip { id: c3, index: 0 });
    assert_eq!(start(s.project(), anchored), Some(f(5)));
    s.undo();
    s.undo();

    // Splitting the anchor clip re-anchors items in the right half; join puts them back.
    let at = |p: &Project| p.timeline.tracks[0].items[0].at;
    ok(&mut s, Command::Split { at: f(77) });
    assert_eq!(
        at(s.project()),
        Place::Anchor {
            clip: c3,
            offset: f(5)
        }
    );
    s.undo();
    let right = ok(&mut s, Command::Split { at: f(73) }).unwrap();
    assert_eq!(
        at(s.project()),
        Place::Anchor {
            clip: right,
            offset: f(2)
        }
    );
    assert_eq!(start(s.project(), anchored), Some(f(75)));
    ok(&mut s, Command::Join { id: c3 });
    assert_eq!(
        at(s.project()),
        Place::Anchor {
            clip: c3,
            offset: f(5)
        }
    );
    s.undo();
    s.undo();

    // Deleting the anchor clip removes its items in the same undo step.
    ok(&mut s, Command::RippleDelete { id: c3 });
    assert_eq!(start(s.project(), anchored), None);
    assert_eq!(start(s.project(), free), Some(f(10)));
    assert_eq!(s.undo(), Some("ripple_delete"));
    assert_eq!(start(s.project(), anchored), Some(f(75)));

    // Anchor / unanchor keep the item where it is.
    ok(&mut s, Command::UnanchorItem { id: anchored });
    ok(&mut s, Command::AnchorItem { id: free, clip: c1 });
    ok(&mut s, Command::RippleDelete { id: c2 });
    assert_eq!(start(s.project(), anchored), Some(f(75)));
    assert_eq!(start(s.project(), free), Some(f(10)));
    assert_eq!(s.project().duration(), f(90), "main 30 + 60");
}

#[test]
fn track_and_item_commands() {
    let mut s = session();
    insert(&mut s, 2, 0, 90);
    let (v2, v3, a1) = (
        track(&mut s, TrackKind::Video),
        track(&mut s, TrackKind::Video),
        track(&mut s, TrackKind::Audio),
    );
    assert_eq!(s.project().timeline.tracks[1].name, "Video 2");
    ok(&mut s, Command::MoveTrack { id: v3, index: 0 });
    let ids: Vec<Id> = s.project().timeline.tracks.iter().map(|t| t.id).collect();
    assert_eq!(ids, [v3, v2, a1]);

    let clip = item(&mut s, v2, Place::Abs(f(10)), 2, 0, 30);
    let snd = item(&mut s, a1, Place::Abs(f(0)), 3, 0, 60);
    assert!(
        s.execute(&Command::AddItem {
            track: a1,
            at: Place::Abs(f(0)),
            item: NewItem::Media {
                media: 2,
                source_in: f(0),
                source_out: f(10)
            }
        })
        .is_err(),
        "silent video can't go on an audio track"
    );
    assert!(
        s.execute(&Command::AddItem {
            track: a1,
            at: Place::Abs(f(0)),
            item: NewItem::Title {
                duration: f(10),
                text: "x".into(),
                style: None,
                position: None
            }
        })
        .is_err()
    );
    assert!(
        s.execute(&Command::MoveItem {
            id: snd,
            track: Some(v2),
            at: Place::Abs(f(0)),
            drag: None
        })
        .is_err(),
        "kinds don't mix"
    );

    // Moves coalesce per drag; move to another video track.
    for (i, at) in [11, 12, 13].into_iter().enumerate() {
        ok(
            &mut s,
            Command::MoveItem {
                id: clip,
                track: (i == 2).then_some(v3),
                at: Place::Abs(f(at)),
                drag: Some(7),
            },
        );
    }
    let p = s.project().clone();
    assert_eq!(p.timeline.tracks[0].items[0].id(), clip);
    assert_eq!(start(&p, clip), Some(f(13)));
    assert_eq!(s.undo(), Some("move_item"));
    assert_eq!(start(s.project(), clip), Some(f(10)));
    s.redo();

    // Trim start keeps the content in place; trim end clamps to the media.
    ok(
        &mut s,
        Command::TrimItem {
            id: clip,
            edge: Edge::Start,
            to: f(20),
            drag: None,
        },
    );
    let p = s.project().clone();
    assert_eq!(start(&p, clip), Some(f(20)));
    assert_eq!(p.clip(clip).unwrap().source_in, f(7));
    assert!(
        s.execute(&Command::TrimItem {
            id: clip,
            edge: Edge::Start,
            to: f(0),
            drag: None
        })
        .is_err(),
        "no footage before 0"
    );
    ok(
        &mut s,
        Command::TrimItem {
            id: clip,
            edge: Edge::End,
            to: f(1_000_000),
            drag: None,
        },
    );
    assert_eq!(s.project().clip(clip).unwrap().source_out, f(1800));

    ok(&mut s, Command::RemoveItem { id: clip });
    assert!(s.project().clip(clip).is_none());
    ok(&mut s, Command::RemoveTrack { id: a1 });
    assert!(s.project().music().is_empty());
    assert!(s.execute(&Command::RemoveTrack { id: a1 }).is_err());
}

#[test]
fn a_plain_single_clip_frame_is_exactly_m2() {
    let mut s = session();
    let c = insert(&mut s, 2, 10, 40);
    let p = s.project();
    assert_eq!(
        p.layers_at(f(5) + Tick(1000)),
        vec![Layer::Video {
            clip: c,
            media: 2,
            source_time: f(15),
            xf: Xf::IDENTITY,
            opacity: 1.0
        }]
    );
    let json = to_json(p);
    assert!(!json.contains("speed") && !json.contains("anim") && !json.contains("\"out\""));
}

#[test]
fn layers_come_bottom_to_top_with_resolved_mix() {
    let mut s = session();
    let main = insert(&mut s, 1, 0, 60);
    let v2 = track(&mut s, TrackKind::Video);
    let broll = item(&mut s, v2, Place::Abs(f(0)), 1, 100, 160);
    let title = ok(
        &mut s,
        Command::AddTitle {
            start: f(0),
            duration: f(60),
            text: "Hi".into(),
            style: None,
            position: None,
        },
    )
    .unwrap();
    let music = ok(
        &mut s,
        Command::AddMusic {
            media: 3,
            start: f(0),
            source_in: f(0),
            source_out: f(60),
        },
    )
    .unwrap();
    let a1 = s.project().timeline.tracks[2].id;
    assert_eq!(s.project().timeline.tracks[1].name, "Titles");
    let layers = s.project().layers_at(f(30));
    assert_eq!(video(&layers[0]), (main, f(30)));
    assert_eq!(video(&layers[1]), (broll, f(130)));
    assert!(
        matches!(&layers[2], Layer::Title { title: t, .. } if t.id == title && t.start == f(0))
    );
    let gains: Vec<(Id, f32, Option<Id>)> = layers[3..]
        .iter()
        .map(|l| match l {
            Layer::Audio {
                clip, gain, strip, ..
            } => (*clip, *gain, *strip),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        gains,
        [
            (main, 1.0, None),
            (broll, 1.0, Some(v2)),
            (music, 1.0, Some(a1))
        ]
    );

    // Mute the B-roll strip, solo the music, pan it, set master.
    let mix = |gain_db, pan, mute, solo| Strip {
        gain_db,
        pan,
        mute,
        solo,
    };
    ok(
        &mut s,
        Command::SetTrackMix {
            track: Some(v2),
            mix: mix(0.0, 0.0, true, false),
            drag: None,
        },
    );
    ok(
        &mut s,
        Command::SetTrackMix {
            track: Some(a1),
            mix: mix(-6.0, -0.5, false, true),
            drag: None,
        },
    );
    ok(
        &mut s,
        Command::SetMasterGain {
            gain_db: -3.0,
            drag: None,
        },
    );
    assert!(
        s.execute(&Command::SetTrackMix {
            track: None,
            mix: mix(0.0, 2.0, false, false),
            drag: None
        })
        .is_err()
    );
    let p = s.project();
    assert_eq!(p.timeline.master_gain_db, -3.0);
    let audio: Vec<(f32, f32)> = p
        .layers_at(f(30))
        .into_iter()
        .filter_map(|l| match l {
            Layer::Audio { gain, pan, .. } => Some((gain, pan)),
            _ => None,
        })
        .collect();
    assert_eq!(audio[0], (0.0, 0.0), "main silenced by the solo");
    assert_eq!(audio[1], (0.0, 0.0), "muted strip is exact zero");
    assert!((audio[2].0 - 10f32.powf(-6.0 / 20.0)).abs() < 1e-6 && audio[2].1 == -0.5);
}

#[test]
fn keyframes_evaluate_in_media_time_and_survive_trims() {
    let mut s = session();
    let c = insert(&mut s, 2, 100, 160);
    let set = |t, v, ease| Command::SetKey {
        target: c,
        prop: Prop::Opacity,
        t: f(t),
        v,
        ease,
        drag: None,
    };
    ok(&mut s, set(110, 0.0, None));
    ok(&mut s, set(130, 1.0, Some(Ease::InOut)));
    ok(&mut s, set(120, 0.5, Some(Ease::Hold)));
    let opacity = |p: &Project, t| match p.layers_at(t)[0] {
        Layer::Video { opacity, .. } => opacity,
        _ => panic!(),
    };
    let p = s.project().clone();
    assert_eq!(opacity(&p, f(0)), 0.0, "held before the first key");
    assert_eq!(opacity(&p, f(15)), 0.25, "linear half way 110..120");
    assert_eq!(opacity(&p, f(25)), 0.5, "hold");
    assert_eq!(opacity(&p, f(40)), 1.0);
    assert!(
        s.execute(&Command::SetParam {
            target: c,
            prop: Prop::Opacity,
            v: 0.3,
            drag: None
        })
        .is_err()
    );
    assert!(s.execute(&set(110, 2.0, None)).is_err(), "out of range");

    // Trimming the in point never moves keys: the same source frame keeps its value.
    ok(
        &mut s,
        Command::TrimStart {
            id: c,
            source_in: f(105),
            drag: None,
        },
    );
    assert_eq!(opacity(s.project(), f(10)), 0.25);
    ok(
        &mut s,
        Command::SetEase {
            target: c,
            prop: Prop::Opacity,
            t: f(110),
            ease: Ease::Hold,
        },
    );
    assert_eq!(opacity(s.project(), f(10)), 0.0);
    for t in [110, 120, 130] {
        ok(
            &mut s,
            Command::RemoveKey {
                target: c,
                prop: Prop::Opacity,
                t: f(t),
            },
        );
    }
    assert_eq!(opacity(s.project(), f(10)), 1.0, "last key was 1.0: fixed");
    assert!(s.project().timeline.main[0].anim.is_empty());

    // Position / scale / rotation on a title, in title time.
    let t = ok(
        &mut s,
        Command::AddTitle {
            start: f(10),
            duration: f(40),
            text: "x".into(),
            style: None,
            position: None,
        },
    )
    .unwrap();
    for (prop, v) in [(Prop::X, 0.2), (Prop::Scale, 2.0), (Prop::Rotation, 90.0)] {
        ok(
            &mut s,
            Command::SetKey {
                target: t,
                prop,
                t: f(0),
                v: prop.default_value(),
                ease: None,
                drag: None,
            },
        );
        ok(
            &mut s,
            Command::SetKey {
                target: t,
                prop,
                t: f(20),
                v,
                ease: None,
                drag: Some(1),
            },
        );
    }
    let xf = |p: &Project, at| {
        p.layers_at(at)
            .into_iter()
            .find_map(|l| match l {
                Layer::Title { xf, .. } => Some(xf),
                _ => None,
            })
            .unwrap()
    };
    let x = xf(s.project(), f(20));
    assert!((x.x - 0.1).abs() < 1e-6 && x.scale == 1.5 && x.rotation == 45.0);
    let right = ok(&mut s, Command::SplitTitle { id: t, at: f(25) }).unwrap();
    assert_eq!(xf(s.project(), f(20)), x, "split keeps keys in place");
    let after = xf(s.project(), f(30));
    assert_eq!(after.rotation, 90.0);
    ok(
        &mut s,
        Command::TrimItem {
            id: right,
            edge: Edge::Start,
            to: f(28),
            drag: None,
        },
    );
    assert_eq!(xf(s.project(), f(30)), after);

    // Volume keys scale the audio gain (dB).
    ok(
        &mut s,
        Command::SetParam {
            target: c,
            prop: Prop::Volume,
            v: -6.0,
            drag: None,
        },
    );
    let m = insert(&mut s, 1, 0, 30);
    ok(
        &mut s,
        Command::SetParam {
            target: m,
            prop: Prop::Volume,
            v: -20.0,
            drag: None,
        },
    );
    let g = s
        .project()
        .layers_at(f(60))
        .into_iter()
        .find_map(|l| match l {
            Layer::Audio { gain, .. } => Some(gain),
            _ => None,
        })
        .unwrap();
    assert!((g - 0.1).abs() < 1e-6);
}

#[test]
fn transitions_sit_on_cuts_use_handles_and_keep_length() {
    let mut s = session();
    let a = insert(&mut s, 2, 100, 160); // 0..60
    let b = insert(&mut s, 2, 300, 340); // 60..100
    let c = insert(&mut s, 2, 0, 30); // 100..130: no handle before its in point
    let len = s.project().duration();
    let frames_before: Vec<Layer> = (0..130)
        .map(|k| s.project().layers_at(f(k))[0].clone())
        .collect();
    let tr = |kind, n| {
        Some(Transition {
            kind,
            duration: f(n),
            ease: Ease::Linear,
        })
    };
    ok(
        &mut s,
        Command::SetTransition {
            clip: a,
            transition: tr(TransitionKind::Dissolve, 10),
            drag: None,
        },
    );
    let p = s.project().clone();
    assert_eq!(p.duration(), len, "track length unchanged");
    assert_eq!(p.transition_window(0), Some((f(55), f(65), 10)));
    for k in 0..130 {
        let l = &p.layers_at(f(k))[0];
        if (55..65).contains(&k) {
            let Layer::Transition {
                a: va,
                b: vb,
                kind,
                progress,
            } = l
            else {
                panic!("frame {k}: {l:?}")
            };
            assert_eq!(*kind, TransitionKind::Dissolve);
            assert_eq!((va.clip, va.source_time), (a, f(100 + k)), "A runs on");
            assert_eq!(
                (vb.clip, vb.source_time),
                (b, f(300 + k - 60)),
                "B starts early"
            );
            assert_eq!(*progress, ((k - 55) as f64 + 0.5) as f32 / 10.0);
        } else {
            assert_eq!(*l, frames_before[k as usize], "frame {k} untouched");
        }
    }

    // Validation: too long, no handle, last clip.
    let bad = |s: &mut Session, clip, t| {
        s.execute(&Command::SetTransition {
            clip,
            transition: t,
            drag: None,
        })
        .is_err()
    };
    assert!(
        bad(&mut s, b, tr(TransitionKind::WipeLeft, 21)),
        "> half of b"
    );
    assert!(
        bad(&mut s, b, tr(TransitionKind::WipeLeft, 4)),
        "c has no handle"
    );
    assert!(
        bad(&mut s, c, tr(TransitionKind::DipBlack, 2)),
        "nothing after"
    );
    assert!(
        !bad(&mut s, b, tr(TransitionKind::WipeRight, 1)),
        "1 frame: all after the cut"
    );

    // A trim that eats the handle drops the transition; so does deleting a side.
    let trim_b = |s: &mut Session, n| {
        ok(
            s,
            Command::TrimStart {
                id: b,
                source_in: f(n),
                drag: None,
            },
        )
    };
    trim_b(&mut s, 5);
    assert!(
        s.project().timeline.main[0].out.is_some(),
        "B has exactly 5 frames"
    );
    s.undo();
    trim_b(&mut s, 4);
    assert!(
        s.project().timeline.main[0].out.is_none(),
        "B handle < 5 frames"
    );
    s.undo();
    assert!(
        s.project().timeline.main[0].out.is_some(),
        "undo brings it back"
    );
    ok(&mut s, Command::RippleDelete { id: b });
    assert!(s.project().timeline.main[0].out.is_none());
    s.undo();
    ok(&mut s, Command::Split { at: f(30) });
    assert!(
        s.project().timeline.main[0].out.is_none(),
        "left half: no out"
    );
    assert!(
        s.project().timeline.main[1].out.is_some(),
        "right half keeps it"
    );
}

#[test]
fn speed_maps_frames_exactly_and_splits_concatenate() {
    for (num, den) in [(1, 4), (1, 2), (3, 2), (2, 1), (4, 1)] {
        let mut s = session();
        let c = insert(&mut s, 2, 0, 120);
        ok(
            &mut s,
            Command::SetSpeed {
                id: c,
                num,
                den,
                keep_pitch: true,
            },
        );
        let p = s.project().clone();
        let r = (i64::from(num), i64::from(den));
        let frames = (120 * r.1 + r.0 - 1) / r.0; // ceil(120 / rate)
        assert_eq!(p.duration(), f(frames), "{num}/{den}");
        let shown: Vec<Tick> = (0..frames)
            .map(|k| video(&p.layers_at(f(k))[0]).1)
            .collect();
        for (k, t) in shown.iter().enumerate() {
            assert_eq!(*t, f(k as i64 * r.0 / r.1), "{num}/{den} frame {k}");
        }
        assert!(p.layers_at(f(frames)).is_empty());

        // Split at 5 frames, then the halves show the same frames as the whole.
        let mut rng = 0x9e37_79b9_u64;
        for _ in 0..5 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let at = 1 + (rng % (frames as u64 - 1)) as i64;
            let _ = s.execute(&Command::Split { at: f(at) });
        }
        let p = s.project().clone();
        assert_eq!(p.duration(), f(frames));
        let after: Vec<Tick> = (0..frames)
            .map(|k| video(&p.layers_at(f(k))[0]).1)
            .collect();
        assert_eq!(after, shown, "{num}/{den} split");
    }

    let mut s = session();
    let c = insert(&mut s, 1, 0, 30);
    assert!(
        s.execute(&Command::SetSpeed {
            id: c,
            num: 1,
            den: 11,
            keep_pitch: true
        })
        .is_err()
    );
    ok(
        &mut s,
        Command::SetSpeed {
            id: c,
            num: 50,
            den: 100,
            keep_pitch: false,
        },
    );
    let sp = s.project().timeline.main[0].speed;
    assert_eq!((sp.num, sp.den, sp.keep_pitch), (1, 2, false), "reduced");
    let audio = s
        .project()
        .layers_at(f(3))
        .into_iter()
        .find_map(|l| match l {
            Layer::Audio {
                rate,
                keep_pitch,
                source_time,
                ..
            } => Some((rate, keep_pitch, source_time)),
            _ => None,
        });
    assert_eq!(audio, Some(((1, 2), false, f(3) / 2)));
}

#[test]
fn v1_and_v2_files_migrate_to_tracks_and_save_as_v3() {
    let p = from_json(include_str!("fixtures/v2.json")).unwrap();
    let tracks = &p.timeline.tracks;
    assert_eq!(tracks.len(), 2);
    assert_eq!(
        (tracks[0].kind, tracks[0].name.as_str()),
        (TrackKind::Video, "Titles")
    );
    assert_eq!(
        (tracks[1].kind, tracks[1].name.as_str()),
        (TrackKind::Audio, "Music")
    );
    assert!(
        p.next_id >= 10 && tracks.iter().all(|t| t.id >= 10),
        "fresh ids"
    );
    let titles = p.titles();
    assert_eq!(titles.len(), 2);
    assert_eq!(
        (titles[0].id, titles[0].start, titles[0].text.as_str()),
        (5, f(10), "Day one")
    );
    assert_eq!((titles[1].id, titles[1].style.size), (9, 48.0));
    let music = p.music();
    assert_eq!(
        (music[0].id, music[0].gain_db, music[0].fade_in),
        (7, -6.0, f(10))
    );
    assert_eq!(p.timeline.main[0].grade.strength, 0.8);
    assert_eq!(p.duration(), f(60));
    let layers = p.layers_at(f(15));
    assert_eq!(video(&layers[0]), (3, f(15)));
    assert!(matches!(&layers[1], Layer::Title { title, .. } if title.id == 5));
    assert!(matches!(layers[2], Layer::Audio { clip: 7, .. }));

    let json = to_json(&p);
    assert!(json.contains(&format!("\"version\": {FORMAT_VERSION}")));
    assert!(!json.contains("\"titles\"") && !json.contains("\"music\""));
    let back = from_json(&json).unwrap();
    assert_eq!(back, p);
    assert_eq!(to_json(&back), json);

    let p = from_json(include_str!("fixtures/v1.json")).unwrap();
    assert_eq!(p.timeline.tracks.len(), 1, "no title track for no titles");
    assert_eq!(p.music()[0].start, f(15));
    assert_eq!(p.next_id, 5);
    assert_eq!(from_json(&to_json(&p)).unwrap(), p);
}

#[test]
fn track_lock_saves_and_older_files_open_unlocked() {
    // A project saved by the last v5 build: two free tracks, no lock field anywhere.
    // (Git may check the file out with Windows line endings.)
    let v5 = &include_str!("fixtures/v5.json").replace("\r\n", "\n");
    assert!(v5.contains("\"version\": 5") && !v5.contains("locked"));
    let p = from_json(v5).unwrap();
    assert_eq!(p.timeline.tracks.len(), 2);
    assert!(p.timeline.tracks.iter().all(|t| !t.locked));
    // Saving it again changes nothing but the version.
    assert_eq!(
        to_json(&p).trim_end(),
        v5.replace("\"version\": 5", &format!("\"version\": {FORMAT_VERSION}"))
            .trim_end()
    );

    let id = p.timeline.tracks[1].id;
    let mut s = Session::new(p);
    ok(&mut s, Command::SetTrackLock { id, locked: true });
    let back = from_json(&to_json(s.project())).unwrap();
    assert_eq!(back, **s.project());
    assert_eq!(
        back.timeline
            .tracks
            .iter()
            .map(|t| t.locked)
            .collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(s.undo(), Some("set_track_lock"));
    assert!(!s.project().timeline.tracks[1].locked);
    // No such track.
    assert!(
        s.execute(&Command::SetTrackLock {
            id: 9999,
            locked: true
        })
        .is_err()
    );
    // A lock that isn't true or false is a broken file, not a guess.
    let bad = to_json(&back).replace("\"locked\": true", "\"locked\": \"yes\"");
    assert!(from_json(&bad).is_err());
}

#[test]
fn new_commands_round_trip_through_json() {
    let cmds = [
        r#"{"cmd":"add_track","kind":"video","name":null,"index":null}"#,
        r#"{"cmd":"add_item","track":4,"at":{"anchor":{"clip":2,"offset":0}},"item":{"kind":"media","media":1,"source_in":0,"source_out":8467200000}}"#,
        r#"{"cmd":"add_item","track":4,"at":{"abs":0},"item":{"kind":"title","duration":8467200000,"text":"x","style":null,"position":null}}"#,
        r#"{"cmd":"move_item","id":5,"track":null,"at":{"abs":0},"drag":3}"#,
        r#"{"cmd":"trim_item","id":5,"edge":"start","to":0,"drag":null}"#,
        r#"{"cmd":"set_key","target":5,"prop":"opacity","t":0,"v":0.5,"ease":{"bezier":[0.1,0.0,0.2,1.0]},"drag":null}"#,
        r#"{"cmd":"set_ease","target":5,"prop":"x","t":0,"ease":"in_out"}"#,
        r#"{"cmd":"set_transition","clip":2,"transition":{"kind":"dip_white","duration":8467200000},"drag":null}"#,
        r#"{"cmd":"set_speed","id":2,"num":1,"den":2,"keep_pitch":true}"#,
        r#"{"cmd":"set_track_mix","track":null,"mix":{"gain_db":-3.0,"pan":0.0,"mute":false,"solo":true},"drag":null}"#,
        r#"{"cmd":"set_master_gain","gain_db":-1.0,"drag":null}"#,
        r#"{"cmd":"set_track_lock","id":4,"locked":true}"#,
        // From a journal written before music sliders sent a gesture number.
        r#"{"cmd":"set_music_gain","id":5,"gain_db":-3.0,"fade_in":0,"fade_out":0}"#,
    ];
    for c in cmds {
        let cmd: Command = serde_json::from_str(c).unwrap_or_else(|e| panic!("{c}: {e}"));
        let back: Command = serde_json::from_str(&serde_json::to_string(&cmd).unwrap()).unwrap();
        assert_eq!(back, cmd);
    }
    let bad = r#"{"cmd":"add_item","track":4,"at":{"abs":0},"item":{"kind":"media","media":1,"source_in":0,"source_out":1,"evil":1}}"#;
    assert!(serde_json::from_str::<Command>(bad).is_err());
}

/// xorshift64: deterministic "random" without a dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// A-CUT-06 style: random multitrack edits, then undo all and redo all, byte-exact.
#[test]
fn multitrack_undo_all_and_redo_all_are_byte_exact() {
    let mut s = Session::new((**session().project()).clone());
    let initial = to_json(s.project());
    let mut rng = Rng(7);
    let mut applied = 0;
    for step in 0..800 {
        let p = s.project().clone();
        let pick = |r: &mut Rng, v: Vec<Id>| {
            v.get(r.next(v.len() as u64) as usize)
                .copied()
                .unwrap_or(999)
        };
        let main: Vec<Id> = p.timeline.main.iter().map(|c| c.id).collect();
        let tracks: Vec<Id> = p.timeline.tracks.iter().map(|t| t.id).collect();
        let items: Vec<Id> = p.items().map(|(_, _, i)| i.id()).collect();
        let targets: Vec<Id> = main.iter().chain(&items).copied().collect();
        let t = |r: &mut Rng| f(r.next(600) as i64);
        let place = |r: &mut Rng| {
            if r.next(2) == 0 {
                Place::Abs(f(r.next(600) as i64))
            } else {
                Place::Anchor {
                    clip: pick(r, main.clone()),
                    offset: f(r.next(40) as i64 - 10),
                }
            }
        };
        let props = [
            Prop::Opacity,
            Prop::X,
            Prop::Scale,
            Prop::Rotation,
            Prop::Volume,
        ];
        let eases = [Ease::Linear, Ease::In, Ease::Out, Ease::InOut, Ease::Hold];
        let cmd = match rng.next(22) {
            0..=2 => Command::InsertClip {
                media: 1 + rng.next(2),
                source_in: t(&mut rng),
                source_out: t(&mut rng),
                index: None,
            },
            3 => Command::AddTrack {
                kind: [TrackKind::Video, TrackKind::Audio][rng.next(2) as usize],
                name: None,
                index: None,
            },
            4 => Command::RemoveTrack {
                id: pick(&mut rng, tracks.clone()),
            },
            5 => Command::MoveTrack {
                id: pick(&mut rng, tracks.clone()),
                index: rng.next(3) as usize,
            },
            6 | 7 => Command::AddItem {
                track: pick(&mut rng, tracks.clone()),
                at: place(&mut rng),
                item: NewItem::Media {
                    media: 1 + rng.next(3),
                    source_in: t(&mut rng),
                    source_out: t(&mut rng),
                },
            },
            8 => Command::MoveItem {
                id: pick(&mut rng, items.clone()),
                track: None,
                at: place(&mut rng),
                drag: Some(step / 4),
            },
            9 => Command::TrimItem {
                id: pick(&mut rng, items.clone()),
                edge: [Edge::Start, Edge::End][rng.next(2) as usize],
                to: t(&mut rng),
                drag: Some(step / 4),
            },
            10 => Command::RemoveItem {
                id: pick(&mut rng, items.clone()),
            },
            11 => Command::AnchorItem {
                id: pick(&mut rng, items.clone()),
                clip: pick(&mut rng, main.clone()),
            },
            12 => Command::UnanchorItem {
                id: pick(&mut rng, items.clone()),
            },
            13 => Command::SetKey {
                target: pick(&mut rng, targets.clone()),
                prop: props[rng.next(5) as usize],
                t: t(&mut rng),
                v: rng.next(10) as f32 / 10.0,
                ease: Some(eases[rng.next(5) as usize]),
                drag: Some(step / 3),
            },
            14 => Command::RemoveKey {
                target: pick(&mut rng, targets.clone()),
                prop: props[rng.next(5) as usize],
                t: t(&mut rng),
            },
            15 => Command::SetTransition {
                clip: pick(&mut rng, main.clone()),
                transition: Some(Transition {
                    kind: TransitionKind::Dissolve,
                    duration: f(1 + rng.next(12) as i64),
                    ease: Ease::InOut,
                }),
                drag: None,
            },
            16 => Command::SetSpeed {
                id: pick(&mut rng, targets.clone()),
                num: 1 + rng.next(4) as u32,
                den: 1 + rng.next(4) as u32,
                keep_pitch: rng.next(2) == 0,
            },
            17 => Command::SetTrackMix {
                track: (rng.next(2) == 0).then(|| pick(&mut rng, tracks.clone())),
                mix: Strip {
                    gain_db: -(rng.next(20) as f32),
                    pan: 0.25,
                    mute: rng.next(3) == 0,
                    solo: rng.next(4) == 0,
                },
                drag: Some(step / 5),
            },
            18 => Command::Split {
                at: Tick(rng.next(p.duration().0.max(1) as u64) as i64),
            },
            19 => Command::RippleDelete {
                id: pick(&mut rng, main.clone()),
            },
            20 => Command::MoveClip {
                id: pick(&mut rng, main.clone()),
                index: rng.next(4) as usize,
            },
            _ => Command::AddTitle {
                start: t(&mut rng),
                duration: f(1 + rng.next(60) as i64),
                text: format!("t{step}"),
                style: None,
                position: None,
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
        // The model's invariants hold after every step.
        let p = s.project();
        for (i, c) in p.timeline.main.iter().enumerate() {
            if c.out.is_some() {
                assert!(p.transition_window(i).is_some());
            }
        }
        assert!(
            p.items().count()
                == p.timeline
                    .tracks
                    .iter()
                    .map(|t| t.items.len())
                    .sum::<usize>(),
            "no dangling anchors"
        );
        let _ = p.layers_at(Tick(rng.next(p.duration().0.max(1) as u64) as i64));
    }
    assert!(applied > 300, "applied {applied}");
    let fin = to_json(s.project());
    assert_eq!(from_json(&fin).map(|p| to_json(&p)), Ok(fin.clone()));
    while s.undo().is_some() {}
    assert_eq!(to_json(s.project()), initial);
    while s.redo().is_some() {}
    assert_eq!(to_json(s.project()), fin);
}

#[test]
fn free_track_clips_follow_the_project_look() {
    let mut s = session();
    let main = insert(&mut s, 1, 0, 30);
    let v2 = track(&mut s, TrackKind::Video);
    let pip = item(&mut s, v2, Place::Abs(f(0)), 2, 0, 30);
    let look = Grade {
        look: Some("silver".into()),
        ..Grade::default()
    };
    ok(
        &mut s,
        Command::SetProjectGrade {
            grade: Some(look.clone()),
            drag: None,
        },
    );
    let p = s.project();
    assert_eq!(p.grade_of(main), Some(&look));
    assert_eq!(p.grade_of(pip), Some(&look), "free-track clip follows too");
    assert_eq!(p.grade_of(9999), None);
}

/// A title longer than a project file may hold is refused, not saved into a file that won't open.
#[test]
fn a_title_too_long_to_reopen_is_refused() {
    let mut s = session();
    let add = |text: String| Command::AddTitle {
        start: f(0),
        duration: f(30),
        text,
        style: None,
        position: None,
    };
    let edit = |id, text: String| Command::EditTitle {
        id,
        start: None,
        duration: None,
        text: Some(text),
        style: None,
        position: None,
    };
    assert!(s.execute(&add("é".repeat(501))).is_err());
    let id = ok(&mut s, add("é".repeat(500))).unwrap();
    assert!(s.execute(&edit(id, "x".repeat(501))).is_err());
    from_json(&to_json(s.project())).unwrap();
}

/// Splitting a clip while it is sped up cuts between two frames of its source; back at normal
/// speed everything after it must still start on a frame.
#[test]
fn a_sped_up_split_keeps_the_frame_grid_back_at_normal_speed() {
    let mut s = session();
    let a = insert(&mut s, 1, 0, 90);
    insert(&mut s, 1, 100, 160);
    let speed = |id, num, den| Command::SetSpeed {
        id,
        num,
        den,
        keep_pitch: true,
    };
    ok(&mut s, speed(a, 3, 2));
    let b = ok(&mut s, Command::Split { at: f(7) }).unwrap(); // source frame 10.5
    ok(&mut s, speed(a, 1, 1));
    ok(&mut s, speed(b, 1, 1));
    let p = s.project();
    for (start, c) in p.main_clips() {
        assert_eq!(
            FPS.snap(start),
            start,
            "clip {} starts between frames",
            c.id
        );
    }
    assert_eq!(p.duration(), f(11 + 80 + 60));
}

/// A long session: thousands of random edits, undos and redos on every kind of clip. Whatever
/// state it reaches must save and open again unchanged, come back from its crash journal, and
/// answer every question the preview and the mixer ask.
#[test]
fn long_random_sessions_always_save_reopen_and_recover() {
    let rounds = std::env::var("EDITELIER_FUZZ_ROUNDS").map_or(6, |v| v.parse().unwrap());
    let edits = std::env::var("EDITELIER_FUZZ_EDITS").map_or(700, |v| v.parse().unwrap());
    let mut applied = 0;
    for seed in 1..=rounds {
        let mut x = 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(seed);
        let mut r = move |n: i64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n.max(1) as u64) as i64
        };
        let mut s = session();
        let base = Project::new(s.project().settings.clone());
        let mut journal: String = (s.project().media.iter())
            .map(|m| {
                Op::Do {
                    cmd: Command::AddMedia {
                        path: m.path.clone(),
                        meta: m.meta.clone(),
                    },
                }
                .line()
            })
            .collect();
        for _ in 0..edits {
            let p = s.project().clone();
            let media: Vec<Id> = p.media.iter().map(|m| m.id).collect();
            let main: Vec<Id> = p.timeline.main.iter().map(|c| c.id).collect();
            let tracks: Vec<Id> = p.timeline.tracks.iter().map(|t| t.id).collect();
            let items: Vec<Id> = p.items().map(|(_, _, i)| i.id()).collect();
            let mut pick = |v: &[Id]| v.get(r(v.len() as i64) as usize).copied().unwrap_or(9999);
            let (m, c, c2, t, i) = (
                pick(&media),
                pick(&main),
                pick(&main),
                pick(&tracks),
                pick(&items),
            );
            let any = if r(2) == 0 { c } else { i };
            let end = p.duration().0 + 1;
            let at = Tick(r(end));
            let prop = [
                Prop::Opacity,
                Prop::X,
                Prop::Y,
                Prop::Scale,
                Prop::Rotation,
                Prop::Volume,
            ][r(6) as usize];
            let (lo, hi) = (*prop.range().start(), *prop.range().end());
            let v = lo + (hi - lo) * r(1001) as f32 / 1000.0;
            let drag = (r(3) == 0).then(|| r(4) as u64);
            let ease = [
                Ease::Hold,
                Ease::Linear,
                Ease::In,
                Ease::Bezier([0.3, -1.7, 0.9, 2.1]),
            ][r(4) as usize];
            let place = if r(2) == 0 {
                Place::Abs(at)
            } else {
                Place::Anchor {
                    clip: c,
                    offset: Tick(r(end) - end / 2),
                }
            };
            let op = match r(40) {
                0..=3 => Op::Undo,
                4..=5 => Op::Redo,
                k => Op::Do {
                    cmd: match k {
                        6..=9 => {
                            let a = r(500);
                            Command::InsertClip {
                                media: m,
                                source_in: f(a),
                                source_out: f(a + 1 + r(200)),
                                index: (r(2) == 0).then(|| r(main.len() as i64 + 1) as usize),
                            }
                        }
                        10 => Command::TrimStart {
                            id: c,
                            source_in: Tick(r(end)),
                            drag,
                        },
                        11 => Command::TrimEnd {
                            id: c,
                            source_out: Tick(r(end)),
                            drag,
                        },
                        12..=14 => Command::Split { at },
                        15 => Command::Join { id: c },
                        16 => Command::RippleDelete { id: c },
                        17 => Command::MoveClip {
                            id: c,
                            index: r(main.len() as i64) as usize,
                        },
                        18 => Command::AddTitle {
                            start: at,
                            duration: f(r(90)),
                            text: ["", "Hi", "👩‍👩‍👧 مرحبا\n", "\u{0}\u{feff}\u{202e}"][r(4) as usize]
                                .into(),
                            style: None,
                            position: None,
                        },
                        19 => Command::SplitTitle { id: i, at },
                        20 => Command::SplitMusic { id: i, at },
                        21 => Command::AddTrack {
                            kind: if r(2) == 0 {
                                TrackKind::Video
                            } else {
                                TrackKind::Audio
                            },
                            name: None,
                            index: None,
                        },
                        22 if r(6) == 0 => Command::RemoveTrack { id: t },
                        22 => Command::MoveTrack {
                            id: t,
                            index: r(tracks.len() as i64) as usize,
                        },
                        23..=25 => {
                            let a = r(500);
                            Command::AddItem {
                                track: t,
                                at: place,
                                item: NewItem::Media {
                                    media: m,
                                    source_in: f(a),
                                    source_out: f(a + 1 + r(200)),
                                },
                            }
                        }
                        26 => Command::MoveItem {
                            id: i,
                            track: (r(2) == 0).then_some(t),
                            at: place,
                            drag,
                        },
                        27..=28 => Command::TrimItem {
                            id: i,
                            edge: if r(2) == 0 { Edge::Start } else { Edge::End },
                            to: at,
                            drag,
                        },
                        29 => Command::AnchorItem { id: i, clip: c },
                        30 => Command::UnanchorItem { id: i },
                        31 => Command::SetParam {
                            target: any,
                            prop,
                            v,
                            drag,
                        },
                        32 => Command::SetKey {
                            target: any,
                            prop,
                            t: at,
                            v,
                            ease: Some(ease),
                            drag,
                        },
                        33 => Command::RemoveItem { id: i },
                        34..=35 => Command::SetTransition {
                            clip: c,
                            transition: Some(Transition {
                                kind: TransitionKind::Dissolve,
                                duration: f(r(30)),
                                ease,
                            }),
                            drag,
                        },
                        36..=37 => Command::SetSpeed {
                            id: any,
                            num: 1 + r(12) as u32,
                            den: 1 + r(12) as u32,
                            keep_pitch: r(2) == 0,
                        },
                        38 => Command::SetMusicGain {
                            id: i,
                            gain_db: r(120) as f32 - 96.0,
                            fade_in: f(r(40)),
                            fade_out: f(r(40)),
                            drag,
                        },
                        _ => Command::SetGrade {
                            clips: vec![c, c2],
                            grade: Grade {
                                look: Some("golden-hour".into()),
                                strength: r(151) as f32 / 100.0,
                                ..Grade::default()
                            },
                            parts: GradeParts::Look,
                            drag,
                        },
                    },
                },
            };
            let done = match &op {
                Op::Do { cmd } => s.execute(cmd).is_ok(),
                Op::Undo => s.undo().is_some(),
                Op::Redo => s.redo().is_some(),
            };
            if !done {
                continue;
            }
            applied += 1;
            journal.push_str(&op.line());
            let p = s.project();
            let json = to_json(p);
            let back = from_json(&json)
                .unwrap_or_else(|e| panic!("seed {seed}: {op:?} made a file that won't open: {e}"));
            assert_eq!(back, **p, "seed {seed}: {op:?} changed by saving");
            // Nothing starts before 0 or is shorter than a frame; every anchor has its clip.
            let frame = p.settings.fps.frame_duration();
            for tr in p.timeline.tracks.iter() {
                for it in tr.items.iter() {
                    assert!(
                        p.resolve(it.at).is_some(),
                        "seed {seed}: {op:?} left an orphan"
                    );
                    assert!(
                        it.len(p.settings.fps) >= frame,
                        "seed {seed}: {op:?} empty item"
                    );
                }
            }
            for c in p.timeline.main.iter() {
                assert!(
                    c.len(p.settings.fps) >= frame,
                    "seed {seed}: {op:?} empty clip"
                );
                assert_eq!(
                    p.settings.fps.snap(c.len(p.settings.fps)),
                    c.len(p.settings.fps),
                    "seed {seed}: {op:?} left the frame grid"
                );
                assert!(
                    c.source_in >= Tick::ZERO && c.source_out <= p.media(c.media).unwrap().end()
                );
            }
            let end = p.duration();
            for t in [Tick::ZERO, Tick(r(end.0 + 1)), end - Tick(1), end] {
                p.layers_at(t);
            }
        }
        let (got, n) = Session::replay(base, journal.lines());
        assert_eq!(n, journal.lines().count(), "seed {seed}");
        assert_eq!(got.project(), s.project(), "seed {seed}: recovered project");
        assert_eq!(got.depth(), s.depth());
    }
    assert!(applied > 1000, "{applied}");
}
