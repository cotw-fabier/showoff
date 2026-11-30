//! Undo and redo over a document.

use crate::command::{Command, CommandError};
use crate::document::Document;
use crate::object::ObjectId;

/// How many undo steps are kept by default.
pub const DEFAULT_UNDO_LIMIT: usize = 200;

struct Entry {
    /// The document before the step.
    before: Document,
    /// The gesture the step belongs to, if any.
    gesture: Option<u64>,
}

/// A document with its undo and redo stacks.
///
/// Steps are whole-document snapshots: a document is a few kilobytes, and
/// snapshots cannot drift the way inverse commands can.
///
/// Undo and redo restore the objects and the crop exactly. The id counter
/// (`next_id`) only ever grows, so within one history an id never names two
/// different objects, even across an undo.
///
/// A drag sends many commands but should undo as one step. Pass the same
/// `gesture` number with each of them (any number that differs from the
/// previous gesture's) and they share a single undo step.
pub struct History {
    doc: Document,
    undo: Vec<Entry>,
    redo: Vec<Document>,
    limit: usize,
}

impl History {
    /// A history starting at `doc`, with nothing to undo.
    pub fn new(doc: Document) -> Self {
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
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Apply a command as its own undo step. See [`History::apply_in_gesture`].
    pub fn apply(&mut self, command: &Command) -> Result<Option<ObjectId>, CommandError> {
        self.apply_in_gesture(command, None)
    }

    /// Apply a command. With `gesture` set, consecutive commands carrying
    /// the same number are undone together.
    ///
    /// A refused command changes nothing, redo stack included. A command
    /// that leaves the document as it was (moving by zero, setting the crop
    /// it already has) adds no undo step and keeps the redo stack. Any other
    /// command empties the redo stack.
    pub fn apply_in_gesture(
        &mut self,
        command: &Command,
        gesture: Option<u64>,
    ) -> Result<Option<ObjectId>, CommandError> {
        let mut next = self.doc.clone();
        let touched = next.apply(command)?;
        if next == self.doc {
            return Ok(touched);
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
        Ok(touched)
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
                self.doc.next_id = self.doc.next_id.max(after.next_id);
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
                self.doc.next_id = self.doc.next_id.max(before.next_id);
                self.undo.push(Entry {
                    before,
                    gesture: None,
                });
                true
            }
            None => false,
        }
    }

    fn trim(&mut self) {
        if self.undo.len() > self.limit {
            let extra = self.undo.len() - self.limit;
            self.undo.drain(..extra);
        }
    }
}
