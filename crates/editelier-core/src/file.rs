//! Project JSON. The file is the project's fields plus a top-level `version`.

use crate::model::{AudioClip, Body, Item, MusicClip, Place, Strip, Title, TitleClip, Track};
use crate::{Anim, Error, Project, Speed, Tick, TrackKind};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The project file format this build writes; it reads every version from 1 up to this one.
/// 2 added clip and project grades (D24), which default to neutral when a v1 file lacks them.
/// 3 added free tracks, keyframes, transitions, speed and the mixer (D26): v1/v2 `titles` and
/// `music` migrate into a "Titles" video track and a "Music" audio track.
/// 4 added per-clip crop, straighten and pan/zoom (`framing`, D27); older files have none, so
/// they read unchanged. The bump keeps older builds from opening (and silently dropping) it.
/// 5 added grade wheels, curves and a creative LUT, and per-media input LUTs (D28); all absent =
/// neutral, so v4 files read unchanged. Every load re-checks grades and framing (hostile files).
/// 6 added the track lock; older files have none, so every track in them opens unlocked.
pub const FORMAT_VERSION: u32 = 6;

#[derive(Serialize)]
struct Out<'a> {
    version: u32,
    #[serde(flatten)]
    project: &'a Project,
}

#[derive(Deserialize)]
struct Version {
    version: u64,
}

/// The v1/v2 lanes that v3 keeps on tracks.
#[derive(Default, Deserialize)]
struct Legacy {
    #[serde(default)]
    titles: Vec<TitleClip>,
    #[serde(default)]
    music: Vec<MusicClip>,
}

#[derive(Deserialize)]
struct LegacyFile {
    timeline: Legacy,
}

pub fn to_json(p: &Project) -> String {
    // Serialising plain structs with string keys can't fail.
    serde_json::to_string_pretty(&Out {
        version: FORMAT_VERSION,
        project: p,
    })
    .unwrap_or_default()
}

/// Parse a project file, refusing versions this build doesn't know before reading anything else.
pub fn from_json(s: &str) -> Result<Project, Error> {
    let json = |e: serde_json::Error| Error::Json(e.to_string());
    let Version { version } = serde_json::from_str(s).map_err(json)?;
    if !(1..=u64::from(FORMAT_VERSION)).contains(&version) {
        return Err(Error::UnsupportedVersion {
            found: version,
            supported: FORMAT_VERSION,
        });
    }
    let mut p = serde_json::from_str::<Project>(s).map_err(json)?;
    let legacy = if version < 3 {
        serde_json::from_str::<LegacyFile>(s)
            .map_err(json)?
            .timeline
    } else {
        Legacy::default()
    };
    // Never hand out an id that's already in the file.
    let tl = &p.timeline;
    let ids = p.media.iter().map(|m| m.id);
    let ids = ids
        .chain(tl.main.iter().map(|c| c.id))
        .chain(tl.tracks.iter().map(|t| t.id))
        .chain(tl.tracks.iter().flat_map(|t| t.items.iter().map(Item::id)))
        .chain(legacy.titles.iter().map(|t| t.id))
        .chain(legacy.music.iter().map(|m| m.id));
    p.next_id = ids.fold(p.next_id, |n, id| n.max(id.saturating_add(1)));
    // After migrating, so v1/v2 titles and music are checked on their new tracks too.
    let p = migrate(p, legacy);
    p.check_loaded()?;
    Ok(p)
}

/// v1/v2 → v3: titles become a "Titles" video track, music a "Music" audio track, both placed
/// absolutely and in file order. Pure; an empty lane makes no track.
fn migrate(mut p: Project, legacy: Legacy) -> Project {
    let titles = legacy.titles.into_iter().map(|t| Item {
        at: Place::Abs(t.start),
        body: Body::Title(Title {
            id: t.id,
            duration: t.duration,
            text: t.text,
            style: t.style,
            position: t.position,
            key_in: Tick::ZERO,
            anim: Anim::default(),
        }),
    });
    let music = legacy.music.into_iter().map(|m| Item {
        at: Place::Abs(m.start),
        body: Body::Audio(AudioClip {
            id: m.id,
            media: m.media,
            source_in: m.source_in,
            source_out: m.source_out,
            gain_db: m.gain_db,
            fade_in: m.fade_in,
            fade_out: m.fade_out,
            speed: Speed::default(),
            anim: Anim::default(),
        }),
    });
    for (kind, name, items) in [
        (TrackKind::Video, "Titles", titles.collect::<Vec<_>>()),
        (TrackKind::Audio, "Music", music.collect()),
    ] {
        if items.is_empty() {
            continue;
        }
        let id = p.alloc_id();
        Arc::make_mut(&mut p.timeline.tracks).push(Track {
            id,
            kind,
            name: name.into(),
            items: Arc::new(items),
            mix: Strip::default(),
            locked: false,
        });
    }
    p
}
