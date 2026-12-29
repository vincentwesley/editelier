//! Every edit is a named, serde-serialisable [`Command`]: the UI, CLI and agent channel all send
//! the same JSON (`{"cmd":"trim_end","id":3,"source_out":...}`), and [`crate::Session`] makes each
//! one undoable. All times are frame-snapped to the project rate so cuts land on frame boundaries.

use crate::model::{
    AudioClip, Body, Clip, Id, Item, MediaKind, MediaMeta, MediaRef, Place, Project, Speed, Strip,
    Title, TitleStyle, Track, TrackKind, Transition,
};
use crate::{Anim, Ease, Error, Framing, Grade, GradeParts, Key, LutRef, Param, Prop};
use craft_time::Tick;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What [`Command::AddItem`] puts on a free track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NewItem {
    /// A video clip on a video track, or a sound on an audio track.
    Media {
        media: Id,
        source_in: Tick,
        source_out: Tick,
    },
    /// Video tracks only. `style` and `position` default to the house style, centred.
    Title {
        duration: Tick,
        text: String,
        style: Option<TitleStyle>,
        position: Option<[f32; 2]>,
    },
}

/// Which edge [`Command::TrimItem`] moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    /// The start moves and the content stays put (the in point follows).
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    /// Add a probed file to the media pool. Returns the media id.
    AddMedia {
        path: String,
        meta: MediaMeta,
    },
    /// Insert a main-track clip before `index` (append when `None`). Returns the clip id.
    InsertClip {
        media: Id,
        source_in: Tick,
        source_out: Tick,
        index: Option<usize>,
    },
    /// Move a main-track clip's in point; downstream clips ripple. `drag` coalesces one gesture.
    TrimStart {
        id: Id,
        source_in: Tick,
        drag: Option<u64>,
    },
    /// Move a main-track clip's out point; downstream clips ripple. `drag` coalesces one gesture.
    TrimEnd {
        id: Id,
        source_out: Tick,
        drag: Option<u64>,
    },
    /// Cut the main-track clip under the playhead at the start of the frame containing `at`.
    /// Items anchored in the right half follow it. Returns the id of the right half.
    Split {
        at: Tick,
    },
    /// Merge main-track clip `id` with the next one (same media, contiguous source, same speed
    /// keys and framing).
    Join {
        id: Id,
    },
    /// Remove a main-track clip and the items anchored to it; the magnetic track closes the gap.
    RippleDelete {
        id: Id,
    },
    /// Reorder a main-track clip to `index`; its anchored items go with it.
    MoveClip {
        id: Id,
        index: usize,
    },
    /// Returns the title id. `style` and `position` default to the house style, centred. Goes on
    /// the top title track (made when there is none).
    AddTitle {
        start: Tick,
        duration: Tick,
        text: String,
        style: Option<TitleStyle>,
        position: Option<[f32; 2]>,
    },
    EditTitle {
        id: Id,
        start: Option<Tick>,
        duration: Option<Tick>,
        text: Option<String>,
        style: Option<TitleStyle>,
        position: Option<[f32; 2]>,
    },
    DeleteTitle {
        id: Id,
    },
    /// Returns the audio item id. Starts at 0 dB with no fades, on the first audio track (made
    /// when there is none).
    AddMusic {
        media: Id,
        start: Tick,
        source_in: Tick,
        source_out: Tick,
    },
    EditMusic {
        id: Id,
        start: Option<Tick>,
        source_in: Option<Tick>,
        source_out: Option<Tick>,
    },
    /// `drag` coalesces one slider gesture (absent in journals written before it existed).
    SetMusicGain {
        id: Id,
        gain_db: f32,
        fade_in: Tick,
        fade_out: Tick,
        #[serde(default)]
        drag: Option<u64>,
    },
    DeleteMusic {
        id: Id,
    },
    /// Rename the project (1..=120 characters after trimming).
    Rename {
        name: String,
    },
    /// Change the canvas size; `aspect` is the shell's aspect id, kept for display.
    SetCanvas {
        aspect: String,
        width: u32,
        height: u32,
    },
    /// Cut title `id` at the frame containing `at`. Returns the id of the right half.
    SplitTitle {
        id: Id,
        at: Tick,
    },
    /// Cut audio item `id` at the frame containing `at`; the halves keep the outer fades.
    /// Returns the id of the right half.
    SplitMusic {
        id: Id,
        at: Tick,
    },
    /// Set `parts` of the grade on main-track clips (copy/paste, multi-select). `drag` coalesces
    /// one strength drag.
    SetGrade {
        clips: Vec<Id>,
        grade: Grade,
        #[serde(default)]
        parts: GradeParts,
        drag: Option<u64>,
    },
    /// Set or clear the project look, used by clips with no look and a neutral fix.
    SetProjectGrade {
        grade: Option<Grade>,
        drag: Option<u64>,
    },
    /// Copy main-track clip `from`'s grade to every main-track clip.
    ApplyGradeToAll {
        from: Id,
    },
    /// Mark video media `media` as Apple Log (or not): its frames decode through the Apple Log
    /// curve instead of the SDR path.
    SetAppleLog {
        media: Id,
        on: bool,
    },
    /// Set or clear video or photo media `media`'s input LUT (camera log to Rec.709, D28).
    SetInputLut {
        media: Id,
        lut: Option<LutRef>,
    },
    /// Add a free track at `index` in the track list (append when `None`). Returns its id.
    AddTrack {
        kind: TrackKind,
        name: Option<String>,
        index: Option<usize>,
    },
    /// Remove a free track and everything on it.
    RemoveTrack {
        id: Id,
    },
    /// Reorder a free track to `index` (video tracks: higher index draws on top).
    MoveTrack {
        id: Id,
        index: usize,
    },
    /// Lock or unlock free track `id` in the editor (saved with the project).
    SetTrackLock {
        id: Id,
        locked: bool,
    },
    /// Put a clip, sound or title on free track `track`. Returns the item id.
    AddItem {
        track: Id,
        at: Place,
        item: NewItem,
    },
    /// Move an item to `at`, optionally onto another track of the same kind.
    MoveItem {
        id: Id,
        track: Option<Id>,
        at: Place,
        drag: Option<u64>,
    },
    /// Move an item's start or end edge to timeline time `to`.
    TrimItem {
        id: Id,
        edge: Edge,
        to: Tick,
        drag: Option<u64>,
    },
    RemoveItem {
        id: Id,
    },
    /// Connect an item to main clip `clip`, keeping where it is now.
    AnchorItem {
        id: Id,
        clip: Id,
    },
    /// Make an anchored item absolute, keeping where it is now.
    UnanchorItem {
        id: Id,
    },
    /// Set an un-keyed property of main clip or item `target`.
    SetParam {
        target: Id,
        prop: Prop,
        v: f32,
        drag: Option<u64>,
    },
    /// Add or replace the key at media time `t` (clips: source time; titles: title time). `ease`
    /// `None` keeps an existing key's easing (new keys: linear).
    SetKey {
        target: Id,
        prop: Prop,
        t: Tick,
        v: f32,
        ease: Option<Ease>,
        drag: Option<u64>,
    },
    /// Remove the key at `t`; removing the last key leaves its value fixed.
    RemoveKey {
        target: Id,
        prop: Prop,
        t: Tick,
    },
    SetEase {
        target: Id,
        prop: Prop,
        t: Tick,
        ease: Ease,
    },
    /// Set (or clear with `None`) the transition on the cut after main clip `clip`.
    SetTransition {
        clip: Id,
        transition: Option<Transition>,
        drag: Option<u64>,
    },
    /// Constant speed `num/den` (1/10..10, each 1..=100) for a main clip or a clip/sound item.
    SetSpeed {
        id: Id,
        num: u32,
        den: u32,
        keep_pitch: bool,
    },
    /// Mixer strip of free track `track`, or of main-track audio when `None`.
    SetTrackMix {
        track: Option<Id>,
        mix: Strip,
        drag: Option<u64>,
    },
    SetMasterGain {
        gain_db: f32,
        drag: Option<u64>,
    },
    /// Crop, straighten and pan/zoom of video clip `id` (main track or a free track). `drag`
    /// coalesces one gesture.
    SetFraming {
        id: Id,
        framing: Framing,
        drag: Option<u64>,
    },
}

/// Gain range a music clip accepts, in dB.
pub const GAIN_DB_RANGE: std::ops::RangeInclusive<f32> = -96.0..=24.0;

/// A playback rate `num/den` a command or a loaded file accepts: 1..=100 each, 0.1x to 10x.
pub(crate) fn check_speed(num: u32, den: u32) -> Result<(), Error> {
    let ok = |v: u32| (1..=100).contains(&v);
    if !ok(num) || !ok(den) || num * 10 < den || num > den * 10 {
        return Err(Error::Invalid("speed must be between 0.1x and 10x"));
    }
    Ok(())
}

impl Command {
    /// The registry id, identical to the JSON `cmd` tag; also the undo label.
    pub fn name(&self) -> &'static str {
        match self {
            Command::AddMedia { .. } => "add_media",
            Command::InsertClip { .. } => "insert_clip",
            Command::TrimStart { .. } => "trim_start",
            Command::TrimEnd { .. } => "trim_end",
            Command::Split { .. } => "split",
            Command::Join { .. } => "join",
            Command::RippleDelete { .. } => "ripple_delete",
            Command::MoveClip { .. } => "move_clip",
            Command::AddTitle { .. } => "add_title",
            Command::EditTitle { .. } => "edit_title",
            Command::DeleteTitle { .. } => "delete_title",
            Command::AddMusic { .. } => "add_music",
            Command::EditMusic { .. } => "edit_music",
            Command::SetMusicGain { .. } => "set_music_gain",
            Command::DeleteMusic { .. } => "delete_music",
            Command::Rename { .. } => "rename",
            Command::SetCanvas { .. } => "set_canvas",
            Command::SplitTitle { .. } => "split_title",
            Command::SplitMusic { .. } => "split_music",
            Command::SetGrade { .. } => "set_grade",
            Command::SetProjectGrade { .. } => "set_project_grade",
            Command::ApplyGradeToAll { .. } => "apply_grade_to_all",
            Command::SetAppleLog { .. } => "set_apple_log",
            Command::SetInputLut { .. } => "set_input_lut",
            Command::AddTrack { .. } => "add_track",
            Command::RemoveTrack { .. } => "remove_track",
            Command::MoveTrack { .. } => "move_track",
            Command::SetTrackLock { .. } => "set_track_lock",
            Command::AddItem { .. } => "add_item",
            Command::MoveItem { .. } => "move_item",
            Command::TrimItem { .. } => "trim_item",
            Command::RemoveItem { .. } => "remove_item",
            Command::AnchorItem { .. } => "anchor_item",
            Command::UnanchorItem { .. } => "unanchor_item",
            Command::SetParam { .. } => "set_param",
            Command::SetKey { .. } => "set_key",
            Command::RemoveKey { .. } => "remove_key",
            Command::SetEase { .. } => "set_ease",
            Command::SetTransition { .. } => "set_transition",
            Command::SetSpeed { .. } => "set_speed",
            Command::SetTrackMix { .. } => "set_track_mix",
            Command::SetMasterGain { .. } => "set_master_gain",
            Command::SetFraming { .. } => "set_framing",
        }
    }

    /// Drag gesture id, for coalescing one mouse drag into one undo step.
    pub fn drag(&self) -> Option<u64> {
        match self {
            Command::TrimStart { drag, .. }
            | Command::TrimEnd { drag, .. }
            | Command::SetMusicGain { drag, .. }
            | Command::SetGrade { drag, .. }
            | Command::SetProjectGrade { drag, .. }
            | Command::MoveItem { drag, .. }
            | Command::TrimItem { drag, .. }
            | Command::SetParam { drag, .. }
            | Command::SetKey { drag, .. }
            | Command::SetTransition { drag, .. }
            | Command::SetTrackMix { drag, .. }
            | Command::SetMasterGain { drag, .. }
            | Command::SetFraming { drag, .. } => *drag,
            _ => None,
        }
    }

    /// Apply to `p` in place. On error `p` may be partly changed; [`crate::Session`] discards it.
    /// Returns the id of anything created. Afterwards, transitions an edit made impossible
    /// (handles or length gone) are dropped.
    pub fn apply(&self, p: &mut Project) -> Result<Option<Id>, Error> {
        let created = self.apply_inner(p)?;
        prune_transitions(p);
        Ok(created)
    }

    fn apply_inner(&self, p: &mut Project) -> Result<Option<Id>, Error> {
        let fps = p.settings.fps;
        let frame = fps.frame_duration();
        let snap = |t: Tick| fps.snap_nearest(t);
        match self {
            Command::AddMedia { path, meta } => {
                if meta.duration < Tick::ZERO {
                    return Err(Error::Invalid("media duration is negative"));
                }
                let id = p.alloc_id();
                Arc::make_mut(&mut p.media).push(MediaRef {
                    id,
                    path: path.clone(),
                    meta: meta.clone(),
                    apple_log: false,
                    input_lut: None,
                });
                Ok(Some(id))
            }
            Command::InsertClip {
                media,
                source_in,
                source_out,
                index,
            } => {
                let m = video_media(p, *media)?;
                let (source_in, source_out) = source_range(*source_in, *source_out, m, p)?;
                let main = &p.timeline.main;
                let index = index.unwrap_or(main.len());
                if index > main.len() {
                    return Err(Error::Invalid("insert index is past the end of the track"));
                }
                let id = p.alloc_id();
                let main = Arc::make_mut(&mut p.timeline.main);
                main.insert(index, Clip::new(id, *media, source_in, source_out));
                drop_out(main, index.checked_sub(1));
                Ok(Some(id))
            }
            Command::TrimStart { id, source_in, .. } => {
                let i = main_index(p, *id)?;
                let c = &mut Arc::make_mut(&mut p.timeline.main)[i];
                c.source_in =
                    snap(*source_in).clamp(Tick::ZERO, (c.source_out - frame).max(Tick::ZERO));
                Ok(None)
            }
            Command::TrimEnd { id, source_out, .. } => {
                let i = main_index(p, *id)?;
                let end = source_end(media_ref(p, p.timeline.main[i].media)?, p);
                let c = &mut Arc::make_mut(&mut p.timeline.main)[i];
                c.source_out =
                    snap(*source_out).clamp(c.source_in + frame, end.max(c.source_in + frame));
                Ok(None)
            }
            Command::Split { at } => {
                let at = fps.snap(*at);
                let (i, start, c) = p
                    .clip_at(at)
                    .ok_or(Error::Invalid("no clip under the playhead"))?;
                if at == start {
                    return Err(Error::Invalid("the playhead is already on a cut"));
                }
                let (left, d) = (c.id, at - start);
                let cut = c.source_in + c.speed.to_source(d);
                if cut <= c.source_in || cut >= c.source_out {
                    return Err(Error::Invalid("the playhead is already on a cut"));
                }
                let id = p.alloc_id();
                let main = Arc::make_mut(&mut p.timeline.main);
                let right = Clip {
                    id,
                    source_in: cut,
                    ..main[i].clone()
                };
                main[i].source_out = cut;
                main[i].out = None;
                main.insert(i + 1, right);
                reanchor(p, left, |off| {
                    Some(if off >= d { (id, off - d) } else { (left, off) })
                });
                Ok(Some(id))
            }
            Command::Join { id } => {
                let i = main_index(p, *id)?;
                let main = &p.timeline.main;
                match main.get(i + 1) {
                    Some(r)
                        if r.media == main[i].media
                            && r.source_in == main[i].source_out
                            && r.speed == main[i].speed
                            && r.anim == main[i].anim
                            && r.framing == main[i].framing =>
                    {
                        let (rid, len) = (r.id, main[i].len(fps));
                        let main = Arc::make_mut(&mut p.timeline.main);
                        let r = main.remove(i + 1);
                        main[i].source_out = r.source_out;
                        main[i].out = r.out;
                        reanchor(p, rid, |off| Some((*id, off + len)));
                        Ok(None)
                    }
                    _ => Err(Error::Invalid(
                        "only a clip followed by its own continuation can be joined",
                    )),
                }
            }
            Command::RippleDelete { id } => {
                let i = main_index(p, *id)?;
                let main = Arc::make_mut(&mut p.timeline.main);
                main.remove(i);
                drop_out(main, i.checked_sub(1));
                reanchor(p, *id, |_| None);
                Ok(None)
            }
            Command::MoveClip { id, index } => {
                let i = main_index(p, *id)?;
                if *index >= p.timeline.main.len() {
                    return Err(Error::Invalid("move index is past the end of the track"));
                }
                let main = Arc::make_mut(&mut p.timeline.main);
                drop_out(main, i.checked_sub(1));
                let mut c = main.remove(i);
                c.out = None;
                main.insert(*index, c);
                drop_out(main, index.checked_sub(1));
                Ok(None)
            }
            Command::AddTitle {
                start,
                duration,
                text,
                style,
                position,
            } => {
                let ti = title_track(p);
                let at = place(p, Place::Abs(*start))?;
                add_title(p, ti, at, *duration, text, style, position)
            }
            Command::EditTitle {
                id,
                start,
                duration,
                text,
                style,
                position,
            } => {
                let (ti, ii) = title_loc(p, *id)?;
                let mut item = p.timeline.tracks[ti].items[ii].clone();
                if let Some(s) = start {
                    item.at = move_start(p, item.at, snap(*s).max(Tick::ZERO))?;
                }
                let Body::Title(t) = &mut item.body else {
                    return Err(Error::NotFound(*id));
                };
                if let Some(d) = duration {
                    t.duration = title_len(*d, p)?;
                }
                if let Some(x) = text {
                    t.text = x.clone();
                }
                if let Some(x) = style {
                    t.style = x.clone();
                }
                if let Some(x) = position {
                    t.position = *x;
                }
                check_title_look(t)?;
                *item_mut(p, ti, ii) = item;
                Ok(None)
            }
            Command::DeleteTitle { id } => {
                let (ti, ii) = title_loc(p, *id)?;
                items_mut(p, ti).remove(ii);
                Ok(None)
            }
            Command::AddMusic {
                media,
                start,
                source_in,
                source_out,
            } => {
                let ti = music_track(p);
                let at = place(p, Place::Abs(*start))?;
                add_media_item(p, ti, at, *media, *source_in, *source_out)
            }
            Command::EditMusic {
                id,
                start,
                source_in,
                source_out,
            } => {
                let (ti, ii) = audio_loc(p, *id)?;
                let mut item = p.timeline.tracks[ti].items[ii].clone();
                if let Some(s) = start {
                    item.at = move_start(p, item.at, snap(*s).max(Tick::ZERO))?;
                }
                let Body::Audio(c) = &mut item.body else {
                    return Err(Error::NotFound(*id));
                };
                let m = audio_media(p, c.media)?;
                (c.source_in, c.source_out) = source_range(
                    source_in.unwrap_or(c.source_in),
                    source_out.unwrap_or(c.source_out),
                    m,
                    p,
                )?;
                fit_fades(c, fps);
                *item_mut(p, ti, ii) = item;
                Ok(None)
            }
            Command::SetMusicGain {
                id,
                gain_db,
                fade_in,
                fade_out,
                ..
            } => {
                let (ti, ii) = audio_loc(p, *id)?;
                if !GAIN_DB_RANGE.contains(gain_db) {
                    return Err(Error::Invalid("gain must be between -96 dB and +24 dB"));
                }
                let len = p.timeline.tracks[ti].items[ii].len(fps);
                if *fade_in < Tick::ZERO || *fade_out < Tick::ZERO || *fade_in + *fade_out > len {
                    return Err(Error::Invalid(
                        "fades must be non-negative and fit inside the clip",
                    ));
                }
                if let Body::Audio(c) = &mut item_mut(p, ti, ii).body {
                    (c.gain_db, c.fade_in, c.fade_out) = (*gain_db, *fade_in, *fade_out);
                }
                Ok(None)
            }
            Command::DeleteMusic { id } => {
                let (ti, ii) = audio_loc(p, *id)?;
                items_mut(p, ti).remove(ii);
                Ok(None)
            }
            Command::Rename { name } => {
                let name = name.trim();
                if name.is_empty() || name.chars().count() > 120 {
                    return Err(Error::Invalid("a project name must be 1 to 120 characters"));
                }
                p.info.name = name.to_owned();
                Ok(None)
            }
            Command::SetCanvas {
                aspect,
                width,
                height,
            } => {
                let ok = |v: &u32| (2..=8192).contains(v) && v.is_multiple_of(2);
                if !ok(width) || !ok(height) || aspect.len() > 16 {
                    return Err(Error::Invalid(
                        "canvas sides must be even and between 2 and 8192 pixels",
                    ));
                }
                (p.settings.width, p.settings.height) = (*width, *height);
                p.info.aspect = aspect.clone();
                Ok(None)
            }
            Command::SplitTitle { id, at } => {
                let (ti, ii) = title_loc(p, *id)?;
                let at = fps.snap(*at);
                let item = &p.timeline.tracks[ti].items[ii];
                let start = resolved(p, item.at)?;
                let Body::Title(t) = &item.body else {
                    return Err(Error::NotFound(*id));
                };
                if at <= start || at >= start + t.duration {
                    return Err(Error::Invalid("the playhead is not inside that title"));
                }
                let d = at - start;
                let mut right = Title {
                    duration: t.duration - d,
                    key_in: t.key_in + d,
                    ..t.clone()
                };
                let right_at = shift(item.at, d);
                right.id = p.alloc_id();
                let rid = right.id;
                let items = items_mut(p, ti);
                if let Body::Title(t) = &mut items[ii].body {
                    t.duration = d;
                }
                items.insert(
                    ii + 1,
                    Item {
                        at: right_at,
                        body: Body::Title(right),
                    },
                );
                Ok(Some(rid))
            }
            Command::SplitMusic { id, at } => {
                let (ti, ii) = audio_loc(p, *id)?;
                let at = fps.snap(*at);
                let item = &p.timeline.tracks[ti].items[ii];
                let start = resolved(p, item.at)?;
                let len = item.len(fps);
                let Body::Audio(c) = &item.body else {
                    return Err(Error::NotFound(*id));
                };
                let cut = c.source_in + c.speed.to_source(at - start);
                if at <= start || at >= start + len || cut <= c.source_in || cut >= c.source_out {
                    return Err(Error::Invalid("the playhead is not inside that music clip"));
                }
                let mut right = AudioClip {
                    source_in: cut,
                    fade_in: Tick::ZERO,
                    ..c.clone()
                };
                right.fade_out = c.fade_out.min(right.len(fps));
                let right_at = shift(item.at, at - start);
                right.id = p.alloc_id();
                let rid = right.id;
                let items = items_mut(p, ti);
                if let Body::Audio(left) = &mut items[ii].body {
                    left.source_out = cut;
                    left.fade_out = Tick::ZERO;
                    left.fade_in = left.fade_in.min(left.len(fps));
                }
                items.insert(
                    ii + 1,
                    Item {
                        at: right_at,
                        body: Body::Audio(right),
                    },
                );
                Ok(Some(rid))
            }
            Command::SetGrade {
                clips,
                grade,
                parts,
                ..
            } => {
                if clips.is_empty() {
                    return Err(Error::Invalid("pick at least one clip to grade"));
                }
                grade.validate()?;
                let at = clips
                    .iter()
                    .map(|id| main_index(p, *id))
                    .collect::<Result<Vec<_>, _>>()?;
                let main = Arc::make_mut(&mut p.timeline.main);
                for i in at {
                    let g = &mut main[i].grade;
                    match parts {
                        GradeParts::All => g.clone_from(grade),
                        GradeParts::Fix => g.fix = grade.fix,
                        GradeParts::Look => {
                            g.look.clone_from(&grade.look);
                            (g.strength, g.skin_protect) = (grade.strength, grade.skin_protect);
                        }
                        GradeParts::Film => g.film = grade.film,
                        GradeParts::Wheels => g.wheels.clone_from(&grade.wheels),
                        GradeParts::Curves => g.curves.clone_from(&grade.curves),
                        GradeParts::Lut => g.lut.clone_from(&grade.lut),
                    }
                }
                Ok(None)
            }
            Command::SetProjectGrade { grade, .. } => {
                if let Some(g) = grade {
                    g.validate()?;
                }
                p.timeline.project_grade.clone_from(grade);
                Ok(None)
            }
            Command::ApplyGradeToAll { from } => {
                let g = p.timeline.main[main_index(p, *from)?].grade.clone();
                for c in Arc::make_mut(&mut p.timeline.main) {
                    c.grade.clone_from(&g);
                }
                Ok(None)
            }
            Command::SetAppleLog { media, on } => {
                if media_ref(p, *media)?.meta.kind != MediaKind::Video {
                    return Err(Error::Invalid("only video can be Apple Log"));
                }
                let m = Arc::make_mut(&mut p.media)
                    .iter_mut()
                    .find(|m| m.id == *media)
                    .expect("checked above");
                m.apple_log = *on;
                Ok(None)
            }
            Command::SetInputLut { media, lut } => {
                if media_ref(p, *media)?.meta.kind == MediaKind::Audio {
                    return Err(Error::Invalid("sound has no picture for a LUT"));
                }
                lut.as_ref().map_or(Ok(()), LutRef::check)?;
                let m = Arc::make_mut(&mut p.media)
                    .iter_mut()
                    .find(|m| m.id == *media)
                    .expect("checked above");
                m.input_lut.clone_from(lut);
                Ok(None)
            }
            Command::AddTrack { kind, name, index } => {
                let n = p.timeline.tracks.iter().filter(|t| t.kind == *kind).count() + 1;
                let name = match name {
                    Some(s) => track_name(s)?,
                    None => match kind {
                        TrackKind::Video => format!("Video {n}"),
                        TrackKind::Audio => format!("Audio {n}"),
                    },
                };
                let index = index.unwrap_or(p.timeline.tracks.len());
                if index > p.timeline.tracks.len() {
                    return Err(Error::Invalid("track index is past the end of the list"));
                }
                Ok(Some(new_track(p, *kind, name, index)))
            }
            Command::RemoveTrack { id } => {
                let i = track_index(p, *id)?;
                Arc::make_mut(&mut p.timeline.tracks).remove(i);
                Ok(None)
            }
            Command::SetTrackLock { id, locked } => {
                let i = track_index(p, *id)?;
                Arc::make_mut(&mut p.timeline.tracks)[i].locked = *locked;
                Ok(None)
            }
            Command::MoveTrack { id, index } => {
                let i = track_index(p, *id)?;
                if *index >= p.timeline.tracks.len() {
                    return Err(Error::Invalid("track index is past the end of the list"));
                }
                let tracks = Arc::make_mut(&mut p.timeline.tracks);
                let t = tracks.remove(i);
                tracks.insert(*index, t);
                Ok(None)
            }
            Command::AddItem { track, at, item } => {
                let ti = track_index(p, *track)?;
                let at = place(p, *at)?;
                match item {
                    NewItem::Media {
                        media,
                        source_in,
                        source_out,
                    } => add_media_item(p, ti, at, *media, *source_in, *source_out),
                    NewItem::Title {
                        duration,
                        text,
                        style,
                        position,
                    } => {
                        if p.timeline.tracks[ti].kind != TrackKind::Video {
                            return Err(Error::Invalid("titles go on video tracks"));
                        }
                        add_title(p, ti, at, *duration, text, style, position)
                    }
                }
            }
            Command::MoveItem { id, track, at, .. } => {
                let (ti, ii) = item_loc(p, *id)?;
                let at = place(p, *at)?;
                let to = match track {
                    Some(t) => track_index(p, *t)?,
                    None => ti,
                };
                if p.timeline.tracks[to].kind != p.timeline.tracks[ti].kind {
                    return Err(Error::Invalid(
                        "items can only move between tracks of the same kind",
                    ));
                }
                let mut item = items_mut(p, ti).remove(ii);
                item.at = at;
                if to == ti {
                    items_mut(p, ti).insert(ii, item);
                } else {
                    items_mut(p, to).push(item);
                }
                Ok(None)
            }
            Command::TrimItem { id, edge, to, .. } => {
                let (ti, ii) = item_loc(p, *id)?;
                let mut item = p.timeline.tracks[ti].items[ii].clone();
                let start = resolved(p, item.at)?;
                let (to, end) = (snap(*to), start + item.len(fps));
                let lim = match &item.body {
                    Body::Clip(c) => Some((c.media, c.speed)),
                    Body::Audio(a) => Some((a.media, a.speed)),
                    Body::Title(_) => None,
                };
                let media_end = match lim {
                    Some((m, _)) => source_end(media_ref(p, m)?, p),
                    None => Tick::MAX,
                };
                match edge {
                    Edge::Start => {
                        if to > end - frame || to < Tick::ZERO {
                            return Err(Error::Invalid("an item must stay at least one frame"));
                        }
                        let d = to - start;
                        match (&mut item.body, lim) {
                            (Body::Title(t), _) => {
                                t.duration -= d;
                                t.key_in += d;
                            }
                            (b, Some((_, speed))) => {
                                let (si, so) = source_mut(b);
                                let v = *si + speed.to_source(d);
                                if v < Tick::ZERO || v >= *so {
                                    return Err(Error::Invalid(
                                        "there is no more footage before the in point",
                                    ));
                                }
                                *si = v;
                            }
                            _ => {}
                        }
                        item.at = shift(item.at, d);
                    }
                    Edge::End => {
                        if to < start + frame {
                            return Err(Error::Invalid("an item must stay at least one frame"));
                        }
                        let l = to - start;
                        match (&mut item.body, lim) {
                            (Body::Title(t), _) => t.duration = l,
                            (b, Some((_, speed))) => {
                                let (si, so) = source_mut(b);
                                *so = (*si + speed.to_source(l)).min(media_end);
                            }
                            _ => {}
                        }
                    }
                }
                if let Body::Audio(a) = &mut item.body {
                    fit_fades(a, fps);
                }
                *item_mut(p, ti, ii) = item;
                Ok(None)
            }
            Command::RemoveItem { id } => {
                let (ti, ii) = item_loc(p, *id)?;
                items_mut(p, ti).remove(ii);
                Ok(None)
            }
            Command::AnchorItem { id, clip } => {
                let (ti, ii) = item_loc(p, *id)?;
                let now = resolved(p, p.timeline.tracks[ti].items[ii].at)?;
                let cs = p.start_of(*clip).ok_or(Error::NotFound(*clip))?;
                item_mut(p, ti, ii).at = Place::Anchor {
                    clip: *clip,
                    offset: now - cs,
                };
                Ok(None)
            }
            Command::UnanchorItem { id } => {
                let (ti, ii) = item_loc(p, *id)?;
                let now = resolved(p, p.timeline.tracks[ti].items[ii].at)?;
                item_mut(p, ti, ii).at = Place::Abs(now);
                Ok(None)
            }
            Command::SetParam {
                target, prop, v, ..
            } => {
                prop.check(*v)?;
                let a = anim_mut(p, *target)?;
                if matches!(a.0.get(prop), Some(Param::Keys(_))) {
                    return Err(Error::Invalid(
                        "this property has keyframes; set a keyframe instead",
                    ));
                }
                if *v == prop.default_value() {
                    a.0.remove(prop);
                } else {
                    a.0.insert(*prop, Param::Fixed(*v));
                }
                Ok(None)
            }
            Command::SetKey {
                target,
                prop,
                t,
                v,
                ease,
                ..
            } => {
                prop.check(*v)?;
                if let Some(e) = ease {
                    e.validate()?;
                }
                let t = snap(*t);
                let a = anim_mut(p, *target)?;
                let param = a.0.entry(*prop).or_insert(Param::Fixed(0.0));
                if let Param::Fixed(_) = param {
                    *param = Param::Keys(Arc::default());
                }
                let Param::Keys(keys) = param else {
                    return Err(Error::Invalid("this property can't take keyframes"));
                };
                let keys = Arc::make_mut(keys);
                let i = keys.partition_point(|k| k.t < t);
                match keys.get_mut(i) {
                    Some(k) if k.t == t => {
                        k.v = *v;
                        if let Some(e) = ease {
                            k.ease = *e;
                        }
                    }
                    _ => keys.insert(
                        i,
                        Key {
                            t,
                            v: *v,
                            ease: ease.unwrap_or_default(),
                        },
                    ),
                }
                Ok(None)
            }
            Command::RemoveKey { target, prop, t } => {
                let t = snap(*t);
                let a = anim_mut(p, *target)?;
                let Some(Param::Keys(keys)) = a.0.get_mut(prop) else {
                    return Err(Error::Invalid("there is no keyframe there"));
                };
                let i = keys
                    .iter()
                    .position(|k| k.t == t)
                    .ok_or(Error::Invalid("there is no keyframe there"))?;
                let k = Arc::make_mut(keys).remove(i);
                if keys.is_empty() {
                    if k.v == prop.default_value() {
                        a.0.remove(prop);
                    } else {
                        a.0.insert(*prop, Param::Fixed(k.v));
                    }
                }
                Ok(None)
            }
            Command::SetEase {
                target,
                prop,
                t,
                ease,
            } => {
                ease.validate()?;
                let t = snap(*t);
                let a = anim_mut(p, *target)?;
                let Some(Param::Keys(keys)) = a.0.get_mut(prop) else {
                    return Err(Error::Invalid("there is no keyframe there"));
                };
                let i = keys
                    .iter()
                    .position(|k| k.t == t)
                    .ok_or(Error::Invalid("there is no keyframe there"))?;
                Arc::make_mut(keys)[i].ease = *ease;
                Ok(None)
            }
            Command::SetTransition {
                clip, transition, ..
            } => {
                let i = main_index(p, *clip)?;
                let tr = match transition {
                    Some(tr) => {
                        let tr = Transition {
                            duration: snap(tr.duration),
                            ..*tr
                        };
                        check_transition(p, i, &tr)?;
                        Some(tr)
                    }
                    None => None,
                };
                Arc::make_mut(&mut p.timeline.main)[i].out = tr;
                Ok(None)
            }
            Command::SetSpeed {
                id,
                num,
                den,
                keep_pitch,
            } => {
                check_speed(*num, *den)?;
                let g = gcd(*num, *den);
                let speed = Speed {
                    num: num / g,
                    den: den / g,
                    keep_pitch: *keep_pitch,
                };
                if let Ok(i) = main_index(p, *id) {
                    Arc::make_mut(&mut p.timeline.main)[i].speed = speed;
                    return Ok(None);
                }
                let (ti, ii) = item_loc(p, *id)?;
                match &mut item_mut(p, ti, ii).body {
                    Body::Clip(c) => c.speed = speed,
                    Body::Audio(a) => {
                        a.speed = speed;
                        fit_fades(a, fps);
                    }
                    Body::Title(_) => return Err(Error::Invalid("titles have no speed")),
                }
                Ok(None)
            }
            Command::SetTrackMix { track, mix, .. } => {
                if !GAIN_DB_RANGE.contains(&mix.gain_db) || !(-1.0..=1.0).contains(&mix.pan) {
                    return Err(Error::Invalid(
                        "gain must be -96 to +24 dB and pan -1 (left) to 1 (right)",
                    ));
                }
                match track {
                    Some(id) => {
                        let i = track_index(p, *id)?;
                        Arc::make_mut(&mut p.timeline.tracks)[i].mix = *mix;
                    }
                    None => p.timeline.main_mix = *mix,
                }
                Ok(None)
            }
            Command::SetMasterGain { gain_db, .. } => {
                if !GAIN_DB_RANGE.contains(gain_db) {
                    return Err(Error::Invalid("gain must be between -96 dB and +24 dB"));
                }
                p.timeline.master_gain_db = *gain_db;
                Ok(None)
            }
            Command::SetFraming { id, framing, .. } => {
                framing.validate()?;
                if let Ok(i) = main_index(p, *id) {
                    Arc::make_mut(&mut p.timeline.main)[i].framing = *framing;
                    return Ok(None);
                }
                let (ti, ii) = item_loc(p, *id)?;
                match &mut item_mut(p, ti, ii).body {
                    Body::Clip(c) => c.framing = *framing,
                    _ => return Err(Error::Invalid("only video clips and photos can be cropped")),
                }
                Ok(None)
            }
        }
    }
}

/// Source in/out of a clip or sound (a title's key time and length).
fn source_mut(b: &mut Body) -> (&mut Tick, &mut Tick) {
    match b {
        Body::Clip(c) => (&mut c.source_in, &mut c.source_out),
        Body::Audio(a) => (&mut a.source_in, &mut a.source_out),
        Body::Title(t) => (&mut t.key_in, &mut t.duration),
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn media_ref(p: &Project, id: Id) -> Result<&MediaRef, Error> {
    p.media(id).ok_or(Error::NotFound(id))
}

fn audio_media(p: &Project, id: Id) -> Result<&MediaRef, Error> {
    let m = media_ref(p, id)?;
    if m.meta.kind == MediaKind::Image || !m.meta.has_audio {
        return Err(Error::Invalid("this media has no audio"));
    }
    Ok(m)
}

fn video_media(p: &Project, id: Id) -> Result<&MediaRef, Error> {
    let m = media_ref(p, id)?;
    if m.meta.kind == MediaKind::Audio {
        return Err(Error::Invalid(
            "audio-only media can't go on the video track",
        ));
    }
    Ok(m)
}

fn main_index(p: &Project, id: Id) -> Result<usize, Error> {
    p.timeline
        .main
        .iter()
        .position(|c| c.id == id)
        .ok_or(Error::NotFound(id))
}

fn track_index(p: &Project, id: Id) -> Result<usize, Error> {
    p.timeline
        .tracks
        .iter()
        .position(|t| t.id == id)
        .ok_or(Error::NotFound(id))
}

fn item_loc(p: &Project, id: Id) -> Result<(usize, usize), Error> {
    p.find_item(id).ok_or(Error::NotFound(id))
}

fn title_loc(p: &Project, id: Id) -> Result<(usize, usize), Error> {
    let (ti, ii) = item_loc(p, id)?;
    match p.timeline.tracks[ti].items[ii].body {
        Body::Title(_) => Ok((ti, ii)),
        _ => Err(Error::NotFound(id)),
    }
}

fn audio_loc(p: &Project, id: Id) -> Result<(usize, usize), Error> {
    let (ti, ii) = item_loc(p, id)?;
    match p.timeline.tracks[ti].items[ii].body {
        Body::Audio(_) => Ok((ti, ii)),
        _ => Err(Error::NotFound(id)),
    }
}

fn items_mut(p: &mut Project, ti: usize) -> &mut Vec<Item> {
    Arc::make_mut(&mut Arc::make_mut(&mut p.timeline.tracks)[ti].items)
}

fn item_mut(p: &mut Project, ti: usize, ii: usize) -> &mut Item {
    &mut items_mut(p, ti)[ii]
}

fn anim_mut(p: &mut Project, id: Id) -> Result<&mut Anim, Error> {
    if let Ok(i) = main_index(p, id) {
        return Ok(&mut Arc::make_mut(&mut p.timeline.main)[i].anim);
    }
    let (ti, ii) = item_loc(p, id)?;
    Ok(item_mut(p, ti, ii).anim_mut())
}

fn resolved(p: &Project, at: Place) -> Result<Tick, Error> {
    p.resolve(at)
        .ok_or(Error::Invalid("the clip this item follows is gone"))
}

/// Snap a placement to the frame grid, never before 0, anchored only to an existing main clip.
fn place(p: &Project, at: Place) -> Result<Place, Error> {
    let snap = |t: Tick| p.settings.fps.snap_nearest(t);
    Ok(match at {
        Place::Abs(t) => Place::Abs(snap(t).max(Tick::ZERO)),
        Place::Anchor { clip, offset } => {
            let s = p.start_of(clip).ok_or(Error::NotFound(clip))?;
            Place::Anchor {
                clip,
                offset: snap(offset).max(-s),
            }
        }
    })
}

fn shift(at: Place, d: Tick) -> Place {
    match at {
        Place::Abs(t) => Place::Abs(t + d),
        Place::Anchor { clip, offset } => Place::Anchor {
            clip,
            offset: offset + d,
        },
    }
}

/// `at` moved so it resolves to `start`, keeping its kind (anchored items stay anchored).
fn move_start(p: &Project, at: Place, start: Tick) -> Result<Place, Error> {
    Ok(shift(at, start - resolved(p, at)?))
}

/// Rewrite every item anchored to main clip `clip`: `f(offset)` gives the new anchor, or `None`
/// to delete the item. Tracks without such items are not copied.
fn reanchor(p: &mut Project, clip: Id, f: impl Fn(Tick) -> Option<(Id, Tick)>) {
    let hit = |i: &Item| matches!(i.at, Place::Anchor { clip: c, .. } if c == clip);
    for ti in 0..p.timeline.tracks.len() {
        if !p.timeline.tracks[ti].items.iter().any(hit) {
            continue;
        }
        items_mut(p, ti).retain_mut(|i| match i.at {
            Place::Anchor { clip: c, offset } if c == clip => match f(offset) {
                Some((clip, offset)) => {
                    i.at = Place::Anchor { clip, offset };
                    true
                }
                None => false,
            },
            _ => true,
        });
    }
}

fn new_track(p: &mut Project, kind: TrackKind, name: String, index: usize) -> Id {
    let id = p.alloc_id();
    Arc::make_mut(&mut p.timeline.tracks).insert(
        index,
        Track {
            id,
            kind,
            name,
            items: Arc::default(),
            mix: Strip::default(),
            locked: false,
        },
    );
    id
}

fn track_name(s: &str) -> Result<String, Error> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 60 {
        return Err(Error::Invalid("a track name must be 1 to 60 characters"));
    }
    Ok(s.to_owned())
}

/// The topmost video track holding titles (or named "Titles"); made on top when there is none.
fn title_track(p: &mut Project) -> usize {
    let found = p.timeline.tracks.iter().rposition(|t| {
        t.kind == TrackKind::Video
            && (t.name == "Titles" || t.items.iter().any(|i| matches!(i.body, Body::Title(_))))
    });
    found.unwrap_or_else(|| {
        let i = p.timeline.tracks.len();
        new_track(p, TrackKind::Video, "Titles".into(), i);
        i
    })
}

/// The first audio track; made at the end when there is none.
fn music_track(p: &mut Project) -> usize {
    let found = p
        .timeline
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Audio);
    found.unwrap_or_else(|| {
        let i = p.timeline.tracks.len();
        new_track(p, TrackKind::Audio, "Music".into(), i);
        i
    })
}

fn add_title(
    p: &mut Project,
    ti: usize,
    at: Place,
    duration: Tick,
    text: &str,
    style: &Option<TitleStyle>,
    position: &Option<[f32; 2]>,
) -> Result<Option<Id>, Error> {
    let mut t = Title {
        id: 0,
        duration: title_len(duration, p)?,
        text: text.to_owned(),
        style: style.clone().unwrap_or_default(),
        position: position.unwrap_or([0.5, 0.5]),
        key_in: Tick::ZERO,
        anim: Anim::default(),
    };
    check_title_look(&t)?;
    t.id = p.alloc_id();
    let id = t.id;
    items_mut(p, ti).push(Item {
        at,
        body: Body::Title(t),
    });
    Ok(Some(id))
}

fn add_media_item(
    p: &mut Project,
    ti: usize,
    at: Place,
    media: Id,
    source_in: Tick,
    source_out: Tick,
) -> Result<Option<Id>, Error> {
    let video = p.timeline.tracks[ti].kind == TrackKind::Video;
    let m = if video {
        video_media(p, media)?
    } else {
        audio_media(p, media)?
    };
    let (source_in, source_out) = source_range(source_in, source_out, m, p)?;
    let id = p.alloc_id();
    let body = if video {
        Body::Clip(Clip::new(id, media, source_in, source_out))
    } else {
        Body::Audio(AudioClip {
            id,
            media,
            source_in,
            source_out,
            gain_db: 0.0,
            fade_in: Tick::ZERO,
            fade_out: Tick::ZERO,
            speed: Speed::default(),
            anim: Anim::default(),
        })
    };
    items_mut(p, ti).push(Item { at, body });
    Ok(Some(id))
}

/// Keep the fades inside the (maybe shorter) clip.
fn fit_fades(c: &mut AudioClip, fps: craft_time::FrameRate) {
    let len = c.len(fps);
    c.fade_in = c.fade_in.min(len);
    c.fade_out = c.fade_out.min(len - c.fade_in);
}

/// Clear the transition out of main clip `i` (if any).
fn drop_out(main: &mut [Clip], i: Option<usize>) {
    if let Some(c) = i.and_then(|i| main.get_mut(i)) {
        c.out = None;
    }
}

/// Whether transition `tr` fits on the cut after main clip `i`: whole frames, at most half of
/// either clip, and enough source handle on both sides (A runs on past its out point, B starts
/// before its in point).
pub(crate) fn check_transition(p: &Project, i: usize, tr: &Transition) -> Result<(), Error> {
    tr.ease.validate()?;
    let fps = p.settings.fps;
    let f = fps.frame_duration();
    let main = &p.timeline.main;
    let (a, b) = match (main.get(i), main.get(i + 1)) {
        (Some(a), Some(b)) => (a, b),
        _ => {
            return Err(Error::Invalid("a transition needs a clip after the cut"));
        }
    };
    let n = fps.frame_at(tr.duration);
    if n < 1 || fps.tick_of(n) != tr.duration {
        return Err(Error::Invalid("a transition is at least one frame long"));
    }
    let (fa, fb) = (fps.frame_at(a.len(fps)), fps.frame_at(b.len(fps)));
    if n > fa / 2 || n > fb / 2 {
        return Err(Error::Invalid(
            "a transition can be at most half as long as either clip",
        ));
    }
    let (before, after) = (n / 2, n - n / 2);
    let a_end = a.source_in + a.speed.to_source(a.len(fps) + f * after);
    if a_end > source_end(media_ref(p, a.media)?, p) {
        return Err(Error::Invalid(
            "not enough footage after the cut for that transition",
        ));
    }
    if b.source_in + b.speed.to_source(-(f * before)) < Tick::ZERO {
        return Err(Error::Invalid(
            "not enough footage before the cut for that transition",
        ));
    }
    Ok(())
}

/// Drop transitions that no longer fit (a trim ate the handle, a speed change shortened a clip).
fn prune_transitions(p: &mut Project) {
    let bad: Vec<usize> = (0..p.timeline.main.len())
        .filter(|&i| {
            p.timeline.main[i]
                .out
                .is_some_and(|tr| check_transition(p, i, &tr).is_err())
        })
        .collect();
    if !bad.is_empty() {
        let main = Arc::make_mut(&mut p.timeline.main);
        for i in bad {
            main[i].out = None;
        }
    }
}

/// Last frame-grid point inside the media.
fn source_end(m: &MediaRef, p: &Project) -> Tick {
    let end = m.end();
    if end == Tick::MAX {
        end
    } else {
        p.settings.fps.snap(end)
    }
}

/// Frame-snap a source range and clamp it to the media; at least one frame long.
fn source_range(
    source_in: Tick,
    source_out: Tick,
    m: &MediaRef,
    p: &Project,
) -> Result<(Tick, Tick), Error> {
    let fps = p.settings.fps;
    let source_in = fps.snap_nearest(source_in).max(Tick::ZERO);
    let source_out = fps.snap_nearest(source_out).min(source_end(m, p));
    if source_out - source_in < fps.frame_duration() {
        return Err(Error::Invalid(
            "a clip must be at least one frame long and inside its media",
        ));
    }
    Ok((source_in, source_out))
}

fn title_len(duration: Tick, p: &Project) -> Result<Tick, Error> {
    let fps = p.settings.fps;
    let d = fps.snap_nearest(duration);
    if d < fps.frame_duration() {
        return Err(Error::Invalid("a title must be at least one frame long"));
    }
    Ok(d)
}

/// Longest title text, in characters: what the UI's box takes, and what opening a project file
/// accepts, so no edit can make a file that won't open again.
pub(crate) const MAX_TITLE: usize = 500;

pub(crate) fn check_title_look(t: &Title) -> Result<(), Error> {
    if t.text.chars().count() > MAX_TITLE {
        return Err(Error::Invalid("a title is longer than 500 characters"));
    }
    let size_ok = t.style.size.is_finite() && t.style.size > 0.0;
    if !size_ok || !t.position.iter().all(|v| v.is_finite()) {
        return Err(Error::Invalid(
            "title size and position must be finite numbers",
        ));
    }
    Ok(())
}
