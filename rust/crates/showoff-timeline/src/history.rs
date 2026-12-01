//! Undo and redo over a video document.

use crate::apply::{Effects, NoEffects};
use crate::command::{Applied, TimelineError, VideoCommand};
use crate::document::VideoDocument;

/// How many undo steps are kept by default.
pub const DEFAULT_UNDO_LIMIT: usize = 200;

struct Entry {
    before: VideoDocument,
    gesture: Option<u64>,
}

/// A video document with its undo and redo stacks, as
/// `showoff_annot::History` is for stills.
///
/// Steps are whole-document snapshots (a document is a few kilobytes plus
/// its annotations). `next_id` only grows across undo and redo, so an id
/// never names two things within one history.
///
/// Commands sent with the same `gesture` number, one after another, share
/// one undo step (a drag). [`end_gesture`](Self::end_gesture) closes it.
pub struct History {
    doc: VideoDocument,
    undo: Vec<Entry>,
    redo: Vec<VideoDocument>,
    limit: usize,
}

impl History {
    /// A history starting at `doc`, with nothing to undo.
    pub fn new(doc: VideoDocument) -> Self {
        Self {
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            limit: DEFAULT_UNDO_LIMIT,
        }
    }

    /// The same history keeping at most `limit` undo steps (at least one).
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self.trim();
        self
    }

    /// The document as it is now.
    pub fn document(&self) -> &VideoDocument {
        &self.doc
    }

    /// Apply a command as its own undo step, without effects.
    pub fn apply(&mut self, cmd: &VideoCommand) -> Result<Applied, TimelineError> {
        self.apply_in_gesture_with(cmd, None, &NoEffects)
    }

    /// Apply a command, without effects. See
    /// [`apply_in_gesture_with`](Self::apply_in_gesture_with).
    pub fn apply_in_gesture(
        &mut self,
        cmd: &VideoCommand,
        gesture: Option<u64>,
    ) -> Result<Applied, TimelineError> {
        self.apply_in_gesture_with(cmd, gesture, &NoEffects)
    }

    /// Apply a command. With `gesture` set, consecutive commands carrying
    /// the same number are undone together.
    ///
    /// A refused command changes nothing, redo stack included. A command
    /// that leaves the document as it was adds no undo step and keeps the
    /// redo stack. Any other command empties the redo stack.
    pub fn apply_in_gesture_with(
        &mut self,
        cmd: &VideoCommand,
        gesture: Option<u64>,
        fx: &dyn Effects,
    ) -> Result<Applied, TimelineError> {
        let mut next = self.doc.clone();
        let applied = next.apply_with(cmd, fx)?;
        self.commit(next, gesture);
        Ok(applied)
    }

    /// Replace the whole document as one undo step (revert). Returns
    /// whether anything changed. `next_id` keeps growing.
    pub fn replace(&mut self, mut doc: VideoDocument) -> bool {
        doc.next_id = doc.next_id.max(self.doc.next_id);
        doc.annotations.next_id = doc.annotations.next_id.max(self.doc.annotations.next_id);
        let changed = doc != self.doc;
        self.commit(doc, None);
        changed
    }

    fn commit(&mut self, next: VideoDocument, gesture: Option<u64>) {
        if next == self.doc {
            return;
        }
        let joins = gesture.is_some()
            && self.redo.is_empty()
            && self.undo.last().is_some_and(|e| e.gesture == gesture);
        let before = std::mem::replace(&mut self.doc, next);
        if !joins {
            self.undo.push(Entry { before, gesture });
            self.trim();
        }
        self.redo.clear();
    }

    /// End the current gesture, so that a later command with the same
    /// number starts a new undo step.
    pub fn end_gesture(&mut self) {
        if let Some(e) = self.undo.last_mut() {
            e.gesture = None;
        }
    }

    /// Whether there is a step to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is a step to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// How many steps can be undone.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// How many steps can be redone.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Undo one step. Returns whether there was one.
    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(e) => {
                let after = std::mem::replace(&mut self.doc, e.before);
                self.keep_ids_growing(&after);
                self.redo.push(after);
                true
            }
            None => false,
        }
    }

    /// Redo one undone step. Returns whether there was one.
    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(d) => {
                let before = std::mem::replace(&mut self.doc, d);
                self.keep_ids_growing(&before);
                self.undo.push(Entry {
                    before,
                    gesture: None,
                });
                true
            }
            None => false,
        }
    }

    fn keep_ids_growing(&mut self, other: &VideoDocument) {
        self.doc.next_id = self.doc.next_id.max(other.next_id);
        self.doc.annotations.next_id = self.doc.annotations.next_id.max(other.annotations.next_id);
    }

    fn trim(&mut self) {
        if self.undo.len() > self.limit {
            let extra = self.undo.len() - self.limit;
            self.undo.drain(..extra);
        }
    }
}
