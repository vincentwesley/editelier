//! Files people really make: picture starting after the sound, uneven frame times, upright phone
//! clips, no sound, an hour long, cut out of the middle of a recording, 4K. The clips are made on
//! the spot with the system FFmpeg (test only) in VP9, so this runs on every system; each frame
//! carries its own grey, and the frame the app shows is compared with the one that was drawn.

use editelier_media::{Error, FrameData, Index, MediaKind, ProbeInfo, Tools, ffmpeg, probe};
use std::path::{Path, PathBuf};
use std::process::Command;

fn tools() -> Option<Tools> {
    if let Ok(t) = Tools::locate() {
        return Some(t);
    }
    // No helper beside the repo (Linux): the system one reads the same files.
    let dir = std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).find(|d| d.join("ffprobe").is_file()))?;
    Some(Tools::in_dir(&dir))
}

/// `args` with `{out}` replaced by a fresh file `name`; `None` (skip) without FFmpeg or VP9.
fn make(name: &str, args: &str) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join("editelier-odd-files");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(name);
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args.split('|').map(|a| a.trim().replace("5.1/", "5.1|")))
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("SKIP: no ffmpeg with VP9 for {name}");
    }
    ok.then_some(out)
}

/// Frame `n` is one flat grey: 20 + (n * 37) mod 200, so neighbours are far apart.
const GREY: &str = "geq=lum='20+mod(N*37,200)':cb=128:cr=128";
const VP9: &str =
    "-c:v | libvpx-vp9 | -lossless | 1 | -deadline | realtime | -cpu-used | 8 | -g | 30";

fn grey_of(n: usize) -> f64 {
    ((20 + (n * 37) % 200) as f64 - 16.0) * 255.0 / 219.0
}

fn open(t: &Tools, path: &Path) -> (ProbeInfo, Index) {
    let p = probe(t, path).unwrap();
    let cache = path.with_extension("cache");
    let _ = std::fs::remove_dir_all(&cache);
    let ix = ffmpeg::index(t, path, &p.video[0], &cache).unwrap();
    (p, ix)
}

/// The app's frame for index entry `n` is drawn frame `want`.
fn shows(t: &Tools, path: &Path, p: &ProbeInfo, ix: &Index, n: usize, want: usize) {
    let f = ffmpeg::frame_at(t, path, &p.video[0], ix, ix.pts[n]).unwrap();
    let FrameData::Cpu { bytes, stride } = f.data else {
        panic!("CPU frame")
    };
    let at = f.height as usize / 2 * stride + f.width as usize / 2 * 4;
    let got = f64::from(bytes[at + 1]);
    assert!(
        (got - grey_of(want)).abs() < 3.0,
        "{}: entry {n} shows {got:.0}, frame {want} is {:.0}",
        path.display(),
        grey_of(want)
    );
}

#[test]
fn picture_that_starts_after_the_sound() {
    let Some(t) = tools() else { return };
    // Screen recorders and browsers: the sound runs before the first picture arrives.
    let Some(path) = make(
        "late.webm",
        &format!(
            "-f | lavfi | -i | nullsrc=s=64x64:r=30:d=3,{GREY} | -f | lavfi | -i | sine=440:d=3.5 | \
             -vf | setpts=PTS+0.4/TB | {VP9} | -c:a | libopus"
        ),
    ) else {
        return;
    };
    let (p, ix) = open(&t, &path);
    assert_eq!(p.kind, MediaKind::Video);
    assert_eq!(ix.pts.len(), 90);
    for n in [0, 1, 12, 45, 89] {
        shows(&t, &path, &p, &ix, n, n);
    }
}

#[test]
fn a_piece_cut_out_of_a_longer_recording() {
    let Some(t) = tools() else { return };
    let Some(path) = make(
        "piece.webm",
        &format!(
            "-f | lavfi | -i | nullsrc=s=64x64:r=30:d=3,{GREY} | -f | lavfi | -i | sine=440:d=3 | \
             -vf | setpts=PTS+1000.25/TB | -af | asetpts=PTS+1000/TB | {VP9} | -c:a | libopus | \
             -avoid_negative_ts | disabled"
        ),
    ) else {
        return;
    };
    let (p, ix) = open(&t, &path);
    for n in [0, 1, 45, 89] {
        shows(&t, &path, &p, &ix, n, n);
    }
}

#[test]
fn uneven_frame_times() {
    let Some(t) = tools() else { return };
    // A phone slowing from 30 to 15 pictures a second in the dark, with a dropped stretch.
    let Some(path) = make(
        "uneven.webm",
        &format!(
            "-f | lavfi | -i | nullsrc=s=64x64:r=30:d=4,{GREY},select='lt(n\\,40)+gt(n\\,60)*not(mod(n\\,2))' | \
             -fps_mode | vfr | {VP9}"
        ),
    ) else {
        return;
    };
    let (p, ix) = open(&t, &path);
    assert!(p.video[0].vfr, "uneven times noticed");
    assert!(p.audio.is_empty(), "no sound track");
    let drawn: Vec<usize> = (0..120)
        .filter(|&n| n < 40 || (n > 60 && n % 2 == 0))
        .collect();
    assert_eq!(ix.pts.len(), drawn.len());
    for n in [0, 39, 40, 41, drawn.len() - 1] {
        shows(&t, &path, &p, &ix, n, drawn[n]);
    }
    // In the gap (1.5 s in) the last picture stays up.
    assert_eq!(ix.frame_at(ix.pts_at_micros(1_500_000)), 39);
}

#[test]
fn phone_clip_held_upright() {
    let Some(t) = tools() else { return };
    let Some(flat) = make(
        "flat.mp4",
        &format!("-f | lavfi | -i | nullsrc=s=128x64:r=30:d=1,{GREY} | {VP9}"),
    ) else {
        return;
    };
    for (turn, code, name) in [
        (90, 8, "up90.mp4"),
        (-90, 6, "up270.mp4"),
        (180, 3, "up180.mp4"),
    ] {
        let Some(path) = make(
            name,
            &format!(
                "-display_rotation | {turn} | -i | {} | -c | copy",
                flat.display()
            ),
        ) else {
            return;
        };
        let (p, ix) = open(&t, &path);
        let v = &p.video[0];
        assert_eq!(v.orientation(), code, "{turn}");
        assert_eq!(
            v.display_size(),
            if turn == 180 { (128, 64) } else { (64, 128) }
        );
        shows(&t, &path, &p, &ix, 17, 17);
    }
}

#[test]
fn an_hour_long() {
    let Some(t) = tools() else { return };
    let Some(path) = make(
        "hour.webm",
        &format!(
            "-f | lavfi | -i | nullsrc=s=32x32:r=2:d=3600,{GREY} | -f | lavfi | -i | sine=440:d=3600 | \
             -vf | setpts=PTS+0.6/TB | {VP9} | -c:a | libopus | -b:a | 16k"
        ),
    ) else {
        return;
    };
    let (p, ix) = open(&t, &path);
    assert_eq!(ix.pts.len(), 7_200);
    let us = p.duration_us.unwrap();
    assert!((us - 3_600_600_000).abs() < 200_000, "{us}");
    for n in [0, 3_601, 7_199] {
        shows(&t, &path, &p, &ix, n, n);
    }
    let mut frames = 0;
    ffmpeg::stream_audio(&t, &path, &p.audio[0], &mut |ch, s| {
        frames += s.len() / ch as usize;
        Ok(())
    })
    .unwrap();
    assert!((frames as i64 - 3600 * 48_000).abs() < 4_800, "{frames}");
}

#[test]
fn four_k_and_sound_only_and_nothing() {
    let Some(t) = tools() else { return };
    if let Some(path) = make(
        "big.webm",
        &format!("-f | lavfi | -i | nullsrc=s=3840x2160:r=30:d=0.1,{GREY} | {VP9}"),
    ) {
        let (p, ix) = open(&t, &path);
        assert!(editelier_media::needs_proxy(&p.video[0], &ix));
        shows(&t, &path, &p, &ix, 2, 2);
    }
    if let Some(path) = make(
        "sound.webm",
        "-f | lavfi | -i | sine=440:d=1 | -c:a | libopus",
    ) {
        assert_eq!(probe(&t, &path).unwrap().kind, MediaKind::Audio);
    }
    let empty = std::env::temp_dir().join("editelier-odd-files/empty.mp4");
    std::fs::write(&empty, b"").unwrap();
    assert!(matches!(probe(&t, &empty), Err(Error::Unsupported(_))));
}

/// Camcorders and film files: speech sits on the centre channel of a 5.1 track.
#[test]
fn speech_on_the_centre_channel_is_heard() {
    let Some(t) = tools() else { return };
    let Some(path) = make(
        "surround.webm",
        "-f | lavfi | -i | sine=440:d=1 | -af | pan=5.1/c2=c0 | -c:a | libopus | -b:a | 256k",
    ) else {
        return;
    };
    let p = probe(&t, &path).unwrap();
    let a = &p.audio[0];
    assert_eq!(a.channels, 6);
    let gains = editelier_media::stereo_gains(a.channels, a.channel_layout.as_deref());
    let (mut left, mut right) = (0f32, 0f32);
    ffmpeg::stream_audio(&t, &path, a, &mut |ch, s| {
        for f in s.chunks_exact(ch as usize) {
            let (l, r) = editelier_media::to_stereo(f, &gains);
            (left, right) = (left.max(l.abs()), right.max(r.abs()));
        }
        Ok(())
    })
    .unwrap();
    assert!(left > 0.05 && (left - right).abs() < 0.01, "{left} {right}");
}

#[test]
fn stereo_and_mono_go_through_untouched() {
    use editelier_media::{stereo_gains, to_stereo};
    assert_eq!(to_stereo(&[0.5], &stereo_gains(1, None)), (0.5, 0.5));
    assert_eq!(
        to_stereo(&[0.5, -0.25], &stereo_gains(2, None)),
        (0.5, -0.25)
    );
    for n in 0..=16 {
        assert_eq!(stereo_gains(n, None).len(), n.max(1) as usize);
    }
}
