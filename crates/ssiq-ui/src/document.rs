//! Project document model with bounded 100-step undo/redo snapshots (`slipsurface.ui.document`).

use std::collections::VecDeque;
use std::path::PathBuf;

use ssiq_core::Project;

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
        }
    }

    pub fn set_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.project = project;
        self.path = path;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.clean_index = Some(0);
        self.current_index = 0;
    }

    pub fn is_dirty(&self) -> bool {
        self.clean_index != Some(self.current_index)
    }

    pub fn mark_clean(&mut self) {
        self.clean_index = Some(self.current_index);
    }

    /// Apply `edit_fn` to a clone of `project` as one undoable step; returns `true` if modified.
    pub fn edit(&mut self, label: impl Into<String>, edit_fn: impl FnOnce(&mut Project)) -> bool {
        let before = self.project.clone();
        let mut candidate = before.clone();
        edit_fn(&mut candidate);
        if candidate == before {
            return false;
        }
        self.project = candidate.clone();
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.pop_front();
            self.clean_index = self.clean_index.and_then(|idx| idx.checked_sub(1));
        } else {
            self.current_index += 1;
        }
        self.undo_stack.push_back(UndoEntry {
            label: label.into(),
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
        self.project = entry.before.clone();
        self.current_index = self.current_index.saturating_sub(1);
        self.redo_stack.push(entry);
        self.redo_stack.last().map(|e| e.label.as_str())
    }

    pub fn redo(&mut self) -> Option<&str> {
        let entry = self.redo_stack.pop()?;
        self.project = entry.after.clone();
        self.current_index += 1;
        self.undo_stack.push_back(entry);
        self.undo_stack.back().map(|e| e.label.as_str())
    }
}
