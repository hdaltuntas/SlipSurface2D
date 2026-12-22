//! Project document model with bounded 100-step undo/redo snapshots.

use std::collections::VecDeque;
use std::path::PathBuf;

use ss2d_core::Project;

pub const MAX_UNDO_STEPS: usize = 100;

#[derive(Debug, Clone)]
pub struct UndoEntry {
    pub label: String,
    pub before: Project,
    pub after: Project,
}

/// Active project document with snapshot-based undo/redo and dirty state tracking.
#[derive(Debug, Clone)]
pub struct Document {
    pub project: Project,
    pub path: Option<PathBuf>,
    undo_stack: VecDeque<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    clean_index: Option<usize>,
    current_index: usize,
    revision: u64,
    /// True while further edits with the same label extend the last undo step.
    group_open: bool,
}

impl Document {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            path: None,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            clean_index: Some(0),
            current_index: 0,
            revision: 0,
            group_open: false,
        }
    }

    pub fn set_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.project = project;
        self.path = path;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.clean_index = Some(0);
        self.current_index = 0;
        self.group_open = false;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn is_dirty(&self) -> bool {
        self.clean_index != Some(self.current_index)
    }

    /// Cheap monotonically increasing marker for any successful document edit, undo or redo.
    ///
    /// Used by the application to decide when analysis results need a staleness check. Display-only
    /// edits also bump it; the caller compares `Project::analysis_inputs()` when the revision changes.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn mark_clean(&mut self) {
        self.clean_index = Some(self.current_index);
        self.group_open = false;
    }

    /// End the current undo step: the next edit starts a new one.
    ///
    /// The application calls this whenever a user gesture ends (mouse released, another field
    /// focused). Edits with the same label within one gesture, such as every frame of a value
    /// drag or every key of a typed name, make up one undo step.
    pub fn end_edit_group(&mut self) {
        self.group_open = false;
    }

    /// Apply `edit_fn` to a clone of `project` as one undoable step, or as part of the previous
    /// one (see `end_edit_group`); returns `true` if modified.
    pub fn edit(&mut self, label: impl Into<String>, edit_fn: impl FnOnce(&mut Project)) -> bool {
        let before = self.project.clone();
        let mut candidate = before.clone();
        edit_fn(&mut candidate);
        if candidate == before {
            return false;
        }
        self.project = candidate.clone();
        self.redo_stack.clear();
        self.revision = self.revision.wrapping_add(1);
        let label = label.into();
        if self.group_open {
            if let Some(last) = self.undo_stack.back_mut().filter(|e| e.label == label) {
                last.after = candidate;
                if last.after == last.before {
                    // Back at the start of the gesture: nothing is left to undo
                    self.undo_stack.pop_back();
                    self.current_index = self.current_index.saturating_sub(1);
                    self.group_open = false;
                }
                return true;
            }
        }
        self.group_open = true;
        // A clean snapshot beyond `current_index` lived in the discarded redo branch. Indices no
        // longer identify that saved state, so forget it instead of letting a new edit at the same
        // index masquerade as clean.
        if self.clean_index.is_some_and(|idx| idx > self.current_index) {
            self.clean_index = None;
        }
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.pop_front();
            self.clean_index = self.clean_index.and_then(|idx| idx.checked_sub(1));
        } else {
            self.current_index += 1;
        }
        self.undo_stack.push_back(UndoEntry {
            label,
            before,
            after: candidate,
        });
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> Option<&str> {
        let entry = self.undo_stack.pop_back()?;
        self.group_open = false;
        self.project = entry.before.clone();
        self.current_index = self.current_index.saturating_sub(1);
        self.redo_stack.push(entry);
        self.revision = self.revision.wrapping_add(1);
        self.redo_stack.last().map(|e| e.label.as_str())
    }

    pub fn redo(&mut self) -> Option<&str> {
        let entry = self.redo_stack.pop()?;
        self.group_open = false;
        self.project = entry.after.clone();
        self.current_index += 1;
        self.undo_stack.push_back(entry);
        self.revision = self.revision.wrapping_add(1);
        self.undo_stack.back().map(|e| e.label.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2d_core::empty_project;

    fn renamed_document() -> Document {
        Document::new(empty_project())
    }

    #[test]
    fn edit_marks_dirty_and_save_marks_clean() {
        let mut doc = renamed_document();
        assert!(!doc.is_dirty());
        assert!(doc.edit("edit", |p| p.summary.title = "edited".to_string()));
        assert!(doc.is_dirty());
        doc.mark_clean();
        assert!(!doc.is_dirty());
    }

    #[test]
    fn edits_of_one_gesture_are_one_undo_step() {
        let mut doc = renamed_document();
        let start = doc.project.summary.title.clone();
        for i in 0..3 * MAX_UNDO_STEPS {
            doc.edit("drag", |p| p.summary.title = format!("a{i}"));
        }
        doc.end_edit_group();
        doc.edit("drag", |p| p.summary.title = "b".to_string());
        doc.undo();
        assert_eq!(
            doc.project.summary.title,
            format!("a{}", 3 * MAX_UNDO_STEPS - 1)
        );
        doc.undo();
        assert_eq!(doc.project.summary.title, start);
        assert!(!doc.can_undo());
        assert!(!doc.is_dirty());
    }

    #[test]
    fn a_gesture_that_returns_to_its_start_leaves_no_undo_step() {
        let mut doc = renamed_document();
        let start = doc.project.summary.title.clone();
        doc.edit("drag", |p| p.summary.title = "x".to_string());
        doc.edit("drag", |p| p.summary.title.clone_from(&start));
        assert!(!doc.can_undo());
        assert!(!doc.is_dirty());
    }

    #[test]
    fn saving_or_another_label_starts_a_new_undo_step() {
        let mut doc = renamed_document();
        doc.edit("one", |p| p.summary.title = "1".to_string());
        doc.mark_clean();
        doc.edit("one", |p| p.summary.title = "2".to_string());
        assert!(doc.is_dirty());
        doc.edit("two", |p| p.summary.title = "3".to_string());
        doc.undo();
        assert_eq!(doc.project.summary.title, "2");
        doc.undo();
        assert!(!doc.is_dirty());
    }

    #[test]
    fn save_undo_then_new_edit_stays_dirty() {
        let mut doc = renamed_document();
        doc.edit("one", |p| p.summary.title = "one".to_string());
        doc.mark_clean();
        doc.edit("two", |p| p.summary.title = "two".to_string());
        doc.mark_clean();
        doc.undo();
        doc.edit("three", |p| p.summary.title = "three".to_string());
        assert!(
            doc.is_dirty(),
            "project differs from the saved state but is reported clean"
        );
    }

    #[test]
    fn save_undo_redo_returns_to_clean_state() {
        let mut doc = renamed_document();
        doc.edit("one", |p| p.summary.title = "one".to_string());
        doc.mark_clean();
        doc.edit("two", |p| p.summary.title = "two".to_string());
        doc.mark_clean();
        doc.undo();
        assert!(doc.is_dirty());
        doc.redo();
        assert!(!doc.is_dirty());
    }

    #[test]
    fn revision_changes_on_every_successful_history_operation() {
        let mut doc = renamed_document();
        let r0 = doc.revision();
        doc.edit("one", |p| p.summary.title = "one".to_string());
        let r1 = doc.revision();
        assert_ne!(r0, r1);
        doc.undo();
        let r2 = doc.revision();
        assert_ne!(r1, r2);
        doc.redo();
        let r3 = doc.revision();
        assert_ne!(r2, r3);
        // A no-op edit must not bump the revision.
        assert!(!doc.edit("noop", |_| {}));
        assert_eq!(doc.revision(), r3);
    }
}
