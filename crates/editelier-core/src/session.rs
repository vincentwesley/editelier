//! Undo/redo over copy-on-write project snapshots, and the crash journal's line format (D26).

use crate::{Command, Error, Id, Project};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// One journalled state change: a command that succeeded, an undo or a redo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    Do { cmd: Command },
    Undo,
    Redo,
}

impl Op {
    pub fn line(&self) -> String {
        // A plain enum of plain structs: serialising can't fail.
        seal(&serde_json::to_string(self).unwrap_or_default())
    }
}

/// A journal line: 8 hex digits of the CRC-32 of `json`, a space, `json`, a newline.
pub fn seal(json: &str) -> String {
    format!("{:08x} {json}\n", crc32fast::hash(json.as_bytes()))
}

/// The JSON of a sealed line (trailing newline optional), or `None` when it is torn or its CRC
/// doesn't match.
pub fn unseal(line: &str) -> Option<&str> {
    let line = line.strip_suffix('\n').unwrap_or(line);
    let (crc, json) = line.split_once(' ')?;
    (crc.len() == 8 && u32::from_str_radix(crc, 16).ok()? == crc32fast::hash(json.as_bytes()))
        .then_some(json)
}

struct Entry {
    label: &'static str,
    state: Arc<Project>,
    drag: Option<u64>,
}

/// Undo steps kept; the oldest go first. Each step can hold its own copy of the track it changed
/// (about 280 bytes a clip), so a day of edits on a long film would otherwise fill the memory.
pub const MAX_UNDO: usize = 1000;

/// The open project plus its history. Every edit goes through [`Session::execute`].
pub struct Session {
    project: Arc<Project>,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

impl Session {
    pub fn new(project: Project) -> Self {
        Session {
            project: Arc::new(project),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }

    /// Apply `cmd` as one undo step; a failed command leaves everything untouched. Consecutive
    /// commands of one kind with the same `drag` id (trims or strength from one mouse drag) share a single undo step.
    pub fn execute(&mut self, cmd: &Command) -> Result<Option<Id>, Error> {
        let mut next = (*self.project).clone();
        let created = cmd.apply(&mut next)?;
        let drag = cmd.drag();
        let coalesce = drag.is_some()
            && self.redo.is_empty()
            && self
                .undo
                .last()
                .is_some_and(|e| e.drag == drag && e.label == cmd.name());
        let before = std::mem::replace(&mut self.project, Arc::new(next));
        if !coalesce {
            if self.undo.len() >= MAX_UNDO {
                self.undo.remove(0);
            }
            self.undo.push(Entry {
                label: cmd.name(),
                state: before,
                drag,
            });
        }
        self.redo.clear();
        Ok(created)
    }

    /// Undo the last step; returns its label, or `None` when there's nothing to undo.
    pub fn undo(&mut self) -> Option<&'static str> {
        let e = self.undo.pop()?;
        let after = std::mem::replace(&mut self.project, e.state);
        self.redo.push(Entry {
            label: e.label,
            state: after,
            drag: e.drag,
        });
        Some(e.label)
    }

    /// Redo the last undone step; returns its label.
    pub fn redo(&mut self) -> Option<&'static str> {
        let e = self.redo.pop()?;
        let before = std::mem::replace(&mut self.project, e.state);
        self.undo.push(Entry {
            label: e.label,
            state: before,
            drag: e.drag,
        });
        Some(e.label)
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.last().map(|e| e.label)
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(|e| e.label)
    }

    /// (undo steps, redo steps).
    pub fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// Rebuild a session (project and undo history) from `base` and journal lines. Replay stops
    /// at the first torn, CRC-bad or unparsable line, or an op that no longer applies; returns
    /// the session and how many lines were applied. Never panics on bad input.
    pub fn replay<'a>(base: Project, lines: impl IntoIterator<Item = &'a str>) -> (Session, usize) {
        let mut s = Session::new(base);
        let mut n = 0;
        for line in lines {
            let Some(op) = unseal(line).and_then(|j| serde_json::from_str::<Op>(j).ok()) else {
                break;
            };
            let ok = match &op {
                Op::Do { cmd } => s.execute(cmd).is_ok(),
                Op::Undo => s.undo().is_some(),
                Op::Redo => s.redo().is_some(),
            };
            if !ok {
                break;
            }
            n += 1;
        }
        (s, n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MediaKind, MediaMeta, Settings, TICKS_PER_SECOND, Tick, to_json};

    fn ops() -> Vec<Op> {
        let meta = MediaMeta {
            kind: MediaKind::Video,
            duration: Tick(60 * TICKS_PER_SECOND),
            fps: None,
            is_vfr: false,
            has_audio: false,
        };
        let mut v = vec![Op::Do {
            cmd: Command::AddMedia {
                path: "a.mp4".into(),
                meta,
            },
        }];
        for i in 0..6 {
            v.push(Op::Do {
                cmd: Command::InsertClip {
                    media: 1,
                    source_in: Tick(0),
                    source_out: Tick((i + 1) * TICKS_PER_SECOND),
                    index: None,
                },
            });
        }
        v.extend([Op::Undo, Op::Undo, Op::Redo]);
        v.push(Op::Do {
            cmd: Command::Split {
                at: Tick(TICKS_PER_SECOND / 2),
            },
        });
        v
    }

    fn base() -> Project {
        Project::new(Settings::default())
    }

    fn live(ops: &[Op]) -> Session {
        let mut s = Session::new(base());
        for op in ops {
            match op {
                Op::Do { cmd } => assert!(s.execute(cmd).is_ok()),
                Op::Undo => assert!(s.undo().is_some()),
                Op::Redo => assert!(s.redo().is_some()),
            }
        }
        s
    }

    fn journal(ops: &[Op]) -> String {
        ops.iter().map(Op::line).collect()
    }

    #[test]
    fn replay_equals_the_live_session() {
        let ops = ops();
        let want = live(&ops);
        let (got, n) = Session::replay(base(), journal(&ops).lines());
        assert_eq!(n, ops.len());
        assert_eq!(to_json(got.project()), to_json(want.project()));
        assert_eq!(got.depth(), want.depth());
        assert_eq!(got.undo_label(), want.undo_label());
        let (mut a, mut b) = (got, want);
        while let Some(l) = b.undo() {
            assert_eq!(a.undo(), Some(l));
            assert_eq!(to_json(a.project()), to_json(b.project()));
        }
    }

    #[test]
    fn a_very_long_history_drops_its_oldest_steps_and_still_recovers() {
        let mut s = Session::new(base());
        let mut text = String::new();
        let n = MAX_UNDO + 40;
        for i in 0..n {
            let cmd = Command::Rename {
                name: format!("v{i}"),
            };
            s.execute(&cmd).unwrap();
            text += &Op::Do { cmd }.line();
        }
        assert_eq!(s.depth(), (MAX_UNDO, 0));
        let (mut back, k) = Session::replay(base(), text.lines());
        assert_eq!((k, back.depth()), (n, s.depth()));
        while back.undo().is_some() {}
        assert_eq!(back.project().info.name, "v39");
        while back.redo().is_some() {}
        assert_eq!(to_json(back.project()), to_json(s.project()));
    }

    #[test]
    fn a_torn_last_line_recovers_the_previous_state_at_every_byte() {
        let ops = ops();
        let text = journal(&ops);
        let last = text[..text.len() - 1].rfind('\n').unwrap() + 1;
        let want = to_json(live(&ops[..ops.len() - 1]).project());
        for cut in last..text.len() - 1 {
            let (s, n) = Session::replay(base(), text[..cut].lines());
            assert_eq!(n, ops.len() - 1, "cut at {cut}");
            assert_eq!(to_json(s.project()), want);
        }
    }

    #[test]
    fn a_crc_bad_middle_line_stops_replay_there() {
        let ops = ops();
        let mut lines: Vec<String> = ops.iter().map(Op::line).collect();
        lines[4] = lines[4].replacen("source_out", "source_ouT", 1);
        let (s, n) = Session::replay(base(), lines.iter().map(String::as_str));
        assert_eq!(n, 4);
        assert_eq!(to_json(s.project()), to_json(live(&ops[..4]).project()));
        // Garbage, unknown fields behind a valid CRC and ops that don't apply never panic.
        let bad = [
            String::new(),
            "zzzzzzzz {}".into(),
            "0 {}".into(),
            "é".into(),
            seal(r#"{"op":"undo","x":1}"#),
            seal(r#"{"op":"do","cmd":{"cmd":"split","at":1,"evil":true}}"#),
            seal(r#"{"op":"redo"}"#),
        ];
        for b in &bad {
            assert_eq!(Session::replay(base(), [b.as_str()]).1, 0, "{b}");
        }
    }
}
