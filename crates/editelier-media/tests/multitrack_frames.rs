//! A-CUT-08: a whole multi-track timeline, frame by frame. The core says which source frame each
//! layer shows, the app's helper decodes it, and every one must match, byte for byte, a reference
//! that plain ffmpeg cut and joined by itself (stricter than comparing framemd5 sums). Runs
//! anywhere: the sources are made here, as lossless VP9. Skips without FFmpeg.

use editelier_core::{
    Command, Ease, FrameRate, Id, Layer, MediaKind, MediaMeta, NewItem, Place, Project, Session,
    Settings, TICKS_PER_SECOND, Tick, TrackKind, Transition, TransitionKind,
};
use editelier_media::{FrameData, Index, Tools, VideoStream, ffmpeg, probe};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod common;
use common::{oracle, tools};

const W: u32 = 160;
const H: u32 = 90;
const LEN: i64 = 90;

fn f(n: i64) -> Tick {
    FrameRate::FPS_30.tick_of(n)
}

struct Source {
    path: PathBuf,
    video: VideoStream,
    index: Index,
}

/// `LEN` frames of a moving pattern; `hue` tells the sources apart, the pattern tells the frames.
fn source(t: &Tools, dir: &Path, name: &str, hue: u32) -> Option<Source> {
    let path = dir.join(format!("{name}.mkv"));
    let made = std::process::Command::new(oracle())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=size={W}x{H}:rate=30:duration=3,hue=h={hue},format=gbrp"
        ))
        .args(["-c:v", "libvpx-vp9", "-lossless", "1", "-g", "30"])
        .args(["-deadline", "realtime", "-cpu-used", "8"])
        .arg(&path)
        .status()
        .map_err(|e| eprintln!("SKIP: oracle ffmpeg not runnable: {e}"))
        .ok()?;
    assert!(made.success(), "making {name}");
    let info = probe(t, &path).unwrap();
    let video = info.video.first().unwrap().clone();
    let index = ffmpeg::index(t, &path, &video, dir).unwrap();
    assert_eq!(index.pts.len() as i64, LEN);
    Some(Source { path, video, index })
}

/// Reference: ffmpeg's own trim + concat of `(source, from, to)` spans, as RGBA frames.
fn reference(srcs: &[Source], spans: &[(usize, i64, i64)]) -> Vec<Vec<u8>> {
    let mut c = std::process::Command::new(oracle());
    c.args(["-v", "error"]);
    for s in srcs {
        c.arg("-i").arg(&s.path);
    }
    let mut g: String = spans
        .iter()
        .enumerate()
        .map(|(k, (s, a, b))| {
            format!("[{s}:v]trim=start_frame={a}:end_frame={b},setpts=PTS-STARTPTS[p{k}];")
        })
        .collect();
    for k in 0..spans.len() {
        g += &format!("[p{k}]");
    }
    g += &format!("concat=n={}:v=1:a=0[out]", spans.len());
    let out = c
        .args(["-filter_complex", &g, "-map", "[out]"])
        .args(["-fps_mode", "passthrough", "-f", "rawvideo"])
        .args(["-pix_fmt", "rgba", "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let frames: Vec<Vec<u8>> = out
        .stdout
        .chunks((W * H * 4) as usize)
        .map(<[u8]>::to_vec)
        .collect();
    let want: i64 = spans.iter().map(|(_, a, b)| b - a).sum();
    assert_eq!(frames.len() as i64, want, "reference length");
    frames
}

/// What the app decodes for each `(media, source_time)`, four helpers at a time.
fn decode_all(t: &Tools, srcs: &[Source], want: &[(Id, Tick)]) -> HashMap<(Id, i64), Vec<u8>> {
    let mut todo: Vec<(Id, i64)> = want.iter().map(|(m, t)| (*m, t.0)).collect();
    todo.sort_unstable();
    todo.dedup();
    let (todo, done) = (Mutex::new(todo), Mutex::new(HashMap::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let Some((m, at)) = todo.lock().unwrap().pop() else {
                        return;
                    };
                    let src = &srcs[m as usize - 1];
                    let pts = src.index.pts_at_ticks(at, TICKS_PER_SECOND);
                    let fr = ffmpeg::frame_at(t, &src.path, &src.video, &src.index, pts).unwrap();
                    let bytes = match fr.data {
                        FrameData::Cpu { bytes, .. } => bytes,
                        #[allow(unreachable_patterns)]
                        _ => panic!("the helper hands out CPU frames"),
                    };
                    done.lock().unwrap().insert((m, at), bytes);
                }
            });
        }
    });
    done.into_inner().unwrap()
}

/// One timeline frame: the main picture (or both sides of a transition), then free video tracks
/// bottom to top, then titles.
#[derive(Debug, PartialEq, Clone, Default)]
struct Shown {
    main: Vec<(Id, Tick)>,
    free: Vec<(Id, Tick)>,
    titles: Vec<String>,
}

fn shown(p: &Project, main_len: i64) -> Vec<Shown> {
    (0..p.duration().0 / f(1).0)
        .map(|n| {
            let mut s = Shown::default();
            for l in p.layers_at(f(n)) {
                match l {
                    Layer::Video {
                        media, source_time, ..
                    } if s.main.is_empty() && n < main_len => s.main.push((media, source_time)),
                    Layer::Video {
                        media, source_time, ..
                    } => s.free.push((media, source_time)),
                    Layer::Transition { a, b, .. } => {
                        s.main = vec![(a.media, a.source_time), (b.media, b.source_time)];
                    }
                    Layer::Title { title, .. } => s.titles.push(title.text),
                    Layer::Audio { .. } => {}
                }
            }
            s
        })
        .collect()
}

#[test]
fn a_multi_track_timeline_shows_exactly_the_reference_frames() {
    let Some(t) = tools() else { return };
    let dir = std::env::temp_dir().join("editelier-multitrack-frames");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut srcs = Vec::new();
    for (name, hue) in [("a", 0), ("b", 90), ("c", 180), ("d", 270), ("e", 45)] {
        let Some(s) = source(&t, &dir, name, hue) else {
            return;
        };
        srcs.push(s);
    }

    // Main: a[10..50] b[20..60] c[15..55], a 10-frame dissolve and an 8-frame wipe on the cuts.
    // Above it: d[5..25] tied to clip 3 at +6, e[0..30] at a fixed frame 30, a title at 70..100.
    let mut s = Session::new(Project::new(Settings {
        width: W,
        height: H,
        fps: FrameRate::FPS_30,
        sample_rate: 48_000,
    }));
    let ok = |s: &mut Session, c: Command| s.execute(&c).unwrap_or_else(|e| panic!("{c:?}: {e}"));
    let media: Vec<Id> = srcs
        .iter()
        .map(|src| {
            ok(
                &mut s,
                Command::AddMedia {
                    path: src.path.display().to_string(),
                    meta: MediaMeta {
                        kind: MediaKind::Video,
                        duration: f(LEN),
                        fps: Some(FrameRate::FPS_30),
                        is_vfr: false,
                        has_audio: false,
                    },
                },
            )
            .unwrap()
        })
        .collect();
    assert_eq!(media, [1, 2, 3, 4, 5]);
    let clips: Vec<Id> = [(1, 10, 50), (2, 20, 60), (3, 15, 55)]
        .map(|(m, a, b)| {
            ok(
                &mut s,
                Command::InsertClip {
                    media: m,
                    source_in: f(a),
                    source_out: f(b),
                    index: None,
                },
            )
            .unwrap()
        })
        .to_vec();
    for (clip, kind, n) in [
        (clips[0], TransitionKind::Dissolve, 10),
        (clips[1], TransitionKind::WipeLeft, 8),
    ] {
        ok(
            &mut s,
            Command::SetTransition {
                clip,
                transition: Some(Transition {
                    kind,
                    duration: f(n),
                    ease: Ease::Linear,
                }),
                drag: None,
            },
        );
    }
    let above = |s: &mut Session, m, a, b, at| {
        let track = ok(
            s,
            Command::AddTrack {
                kind: TrackKind::Video,
                name: None,
                index: None,
            },
        )
        .unwrap();
        ok(
            s,
            Command::AddItem {
                track,
                at,
                item: NewItem::Media {
                    media: m,
                    source_in: f(a),
                    source_out: f(b),
                },
            },
        );
    };
    let tied = Place::Anchor {
        clip: clips[2],
        offset: f(6),
    };
    above(&mut s, 4, 5, 25, tied);
    above(&mut s, 5, 0, 30, Place::Abs(f(30)));
    ok(
        &mut s,
        Command::AddTitle {
            start: f(70),
            duration: f(30),
            text: "Hello".into(),
            style: None,
            position: None,
        },
    );

    // ffmpeg's own version of each layer. Around the cuts it runs on into the spare footage.
    let main = reference(&srcs, &[(0, 10, 50), (1, 20, 60), (2, 15, 55)]);
    let (a, b, c) = (
        reference(&srcs, &[(0, 0, LEN)]),
        reference(&srcs, &[(1, 0, LEN)]),
        reference(&srcs, &[(2, 0, LEN)]),
    );
    let (d, e) = (
        reference(&srcs, &[(3, 5, 25)]),
        reference(&srcs, &[(4, 0, 30)]),
    );
    // Same picture on two frames would let an off-by-one through.
    for v in [&main, &d, &e] {
        assert!(v.windows(2).all(|w| w[0] != w[1]), "frames must differ");
    }

    let before = shown(s.project(), 120);
    assert_eq!(before.len(), 120);
    let every = |v: &[Shown]| -> Vec<(Id, Tick)> {
        v.iter()
            .flat_map(|x| x.main.iter().chain(&x.free).copied())
            .collect()
    };
    let got = decode_all(&t, &srcs, &every(&before));
    let pic = |(m, at): (Id, Tick)| &got[&(m, at.0)];
    for (n, x) in before.iter().enumerate() {
        match n {
            // The dissolve, frames 35..45: both sides, past their cuts.
            35..45 => {
                assert!(*pic(x.main[0]) == a[n + 10], "dissolve out side, frame {n}");
                assert!(*pic(x.main[1]) == b[n - 20], "dissolve in side, frame {n}");
            }
            // The wipe, frames 76..84.
            76..84 => {
                assert!(*pic(x.main[0]) == b[n - 20], "wipe out side, frame {n}");
                assert!(*pic(x.main[1]) == c[n - 65], "wipe in side, frame {n}");
            }
            _ => {
                assert_eq!(x.main.len(), 1, "frame {n}");
                assert!(*pic(x.main[0]) == main[n], "main, frame {n}");
            }
        }
        // d follows clip 3 (starts at 80) by 6 frames; e sits at 30 whatever main does.
        let mut want: Vec<&Vec<u8>> = Vec::new();
        want.extend((86..106).contains(&n).then(|| &d[n - 86]));
        want.extend((30..60).contains(&n).then(|| &e[n - 30]));
        assert_eq!(x.free.len(), want.len(), "layers above main, frame {n}");
        assert!(
            x.free.iter().zip(want).all(|(g, w)| pic(*g) == w),
            "above main, frame {n}"
        );
        assert_eq!(!x.titles.is_empty(), (70..100).contains(&n), "title, {n}");
    }

    // Delete clip 2: everything after it moves up by exactly its 40 frames, and what is tied to
    // clip 3 comes along; what sits at a fixed time stays.
    ok(&mut s, Command::RippleDelete { id: clips[1] });
    let after = shown(s.project(), 80);
    let cut = reference(&srcs, &[(0, 10, 50), (2, 15, 55)]);
    let got = decode_all(&t, &srcs, &every(&after));
    for n in 0..80 {
        let x = &after[n];
        // The dissolve left with the clip it led into, or now leads into clip 3.
        if x.main.len() == 1 {
            assert!(got[&(x.main[0].0, x.main[0].1.0)] == cut[n], "main {n}");
        } else {
            assert!((35..45).contains(&n), "a transition only on the cut, {n}");
            assert!(got[&(x.main[0].0, x.main[0].1.0)] == a[n + 10], "out {n}");
            assert!(got[&(x.main[1].0, x.main[1].1.0)] == c[n - 25], "in {n}");
        }
        let tied = |v: &Shown| v.free.iter().copied().find(|(m, _)| *m == 4);
        let fixed = |v: &Shown| v.free.iter().copied().find(|(m, _)| *m == 5);
        assert_eq!(tied(x), tied(&before[n + 40]), "tied item, frame {n}");
        assert_eq!(fixed(x), fixed(&before[n]), "fixed item, frame {n}");
    }
    assert!(
        after.iter().skip(70).all(|x| x.titles == ["Hello"]),
        "the title stays at its time"
    );
    s.undo();
    assert_eq!(
        shown(s.project(), 120),
        before,
        "undo brings every frame back"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
