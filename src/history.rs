//! In-memory history management (Undo/Redo) and echo-loop suppression
//! for atomic GUI mutations.
//!
//! This module is 100% pure (no Slint or disk I/O dependencies),
//! preserving the Core vs. GUI decoupling invariant (ADR-01).

use std::collections::VecDeque;
use std::fmt;

/// Default maximum number of steps retained in the history stack.
pub const DEFAULT_MAX_HISTORY_STEPS: usize = 50;

/// Computes a deterministic 64-bit FNV-1a fingerprint for UTF-8 text.
///
/// Unlike `std::collections::hash_map::DefaultHasher`, FNV-1a is
/// completely deterministic across runs and platforms.
pub fn content_fingerprint(content: &str) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    let mut hash = FNV_OFFSET_BASIS;
    for &byte in content.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Self-write guard coordinating GUI mutations with the file watcher (`notify`)
/// without pausing or disarming the watcher.
///
/// Stores the fingerprint of the last content written atomically by the app.
/// When `notify` triggers a reload, if the disk content shares the same
/// fingerprint, the reload is skipped (preventing echo loops). If it differs,
/// an external edit occurred (e.g. from Zed), so the fingerprint is cleared
/// and the UI reload proceeds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SelfWriteGuard {
    last_written_hash: Option<u64>,
}

impl SelfWriteGuard {
    /// Creates an empty guard with no pending writes.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the exact content the GUI just wrote atomically.
    pub fn record_write(&mut self, content: &str) {
        self.last_written_hash = Some(content_fingerprint(content));
    }

    /// Clears any pending fingerprint (e.g. when opening a different board).
    pub fn clear(&mut self) {
        self.last_written_hash = None;
    }

    /// Checks whether the disk content matches our own last write and should
    /// therefore be ignored to avoid a redundant reload.
    ///
    /// If the content differs (real external edit), clears the fingerprint so
    /// subsequent external edits (even reverting to the previous text) are
    /// detected normally.
    pub fn should_ignore_content(&mut self, disk_content: &str) -> bool {
        let Some(expected_hash) = self.last_written_hash else {
            return false;
        };

        if content_fingerprint(disk_content) == expected_hash {
            true
        } else {
            self.last_written_hash = None;
            false
        }
    }
}

/// Single entry in the Undo/Redo history stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub before: String,
    pub after: String,
    pub description: String,
}

/// Result of preparing an Undo or Redo operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingHistoryStep {
    pub target_content: String,
    pub description: String,
}

/// Errors that can occur when operating on `HistoryStack`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryError {
    NothingToUndo,
    NothingToRedo,
    ExternalModificationConflict,
}

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HistoryError::NothingToUndo => write!(f, "Nothing to undo."),
            HistoryError::NothingToRedo => write!(f, "Nothing to redo."),
            HistoryError::ExternalModificationConflict => write!(
                f,
                "The file changed externally; aborting undo/redo to avoid losing changes."
            ),
        }
    }
}

impl std::error::Error for HistoryError {}

/// Bounded Undo/Redo history stack storing in-memory text snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStack {
    undo_stack: VecDeque<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    max_steps: usize,
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HISTORY_STEPS)
    }
}

impl HistoryStack {
    /// Creates a new stack with a maximum step capacity (`max_steps`).
    /// If `max_steps` is 0, no entries are stored.
    pub fn new(max_steps: usize) -> Self {
        Self {
            undo_stack: VecDeque::with_capacity(max_steps.min(64)),
            redo_stack: Vec::new(),
            max_steps,
        }
    }

    /// Clears both stacks (when switching to another board).
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Records a new `before -> after` mutation.
    ///
    /// Does nothing if `before == after`. Any new mutation clears
    /// `redo_stack` (invalidating the future branch).
    pub fn record(
        &mut self,
        before: impl Into<String>,
        after: impl Into<String>,
        description: impl Into<String>,
    ) {
        let before = before.into();
        let after = after.into();
        if before == after || self.max_steps == 0 {
            return;
        }

        self.redo_stack.clear();
        if self.undo_stack.len() >= self.max_steps {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(HistoryEntry {
            before,
            after,
            description: description.into(),
        });
    }

    /// Validates and prepares an undo step without committing the stack transition yet.
    pub fn prepare_undo(
        &self,
        current_disk_content: &str,
    ) -> Result<PendingHistoryStep, HistoryError> {
        let Some(entry) = self.undo_stack.back() else {
            return Err(HistoryError::NothingToUndo);
        };
        if current_disk_content != entry.after {
            return Err(HistoryError::ExternalModificationConflict);
        }
        Ok(PendingHistoryStep {
            target_content: entry.before.clone(),
            description: entry.description.clone(),
        })
    }

    /// Commits the undo step after a successful disk write.
    pub fn commit_undo(&mut self) {
        if let Some(entry) = self.undo_stack.pop_back() {
            self.redo_stack.push(entry);
        }
    }

    /// Validates and prepares a redo step without committing the stack transition yet.
    pub fn prepare_redo(
        &self,
        current_disk_content: &str,
    ) -> Result<PendingHistoryStep, HistoryError> {
        let Some(entry) = self.redo_stack.last() else {
            return Err(HistoryError::NothingToRedo);
        };
        if current_disk_content != entry.before {
            return Err(HistoryError::ExternalModificationConflict);
        }
        Ok(PendingHistoryStep {
            target_content: entry.after.clone(),
            description: entry.description.clone(),
        })
    }

    /// Commits the redo step after a successful disk write.
    pub fn commit_redo(&mut self) {
        if let Some(entry) = self.redo_stack.pop() {
            if self.undo_stack.len() >= self.max_steps && self.max_steps > 0 {
                self.undo_stack.pop_front();
            }
            self.undo_stack.push_back(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn self_write_guard_ignores_matching_content_and_accepts_external_changes() {
        let mut guard = SelfWriteGuard::new();
        assert!(!guard.should_ignore_content("initial state"));

        guard.record_write("state written by gui");
        assert!(guard.should_ignore_content("state written by gui"));
        // Duplicate events for the same file remain ignored until content changes
        assert!(guard.should_ignore_content("state written by gui"));

        // External edit in Zed
        assert!(!guard.should_ignore_content("state edited in zed"));
        // If Zed later reverts to the previous text, it must not be ignored anymore
        assert!(!guard.should_ignore_content("state written by gui"));
    }

    #[test]
    fn history_stack_record_undo_redo_and_truncate_future() {
        let mut history = HistoryStack::new(10);
        history.record("v0", "v1", "move 1");
        history.record("v1", "v2", "move 2");

        assert_eq!(history.undo_len(), 2);
        assert_eq!(history.redo_len(), 0);

        let step1 = history.prepare_undo("v2").expect("must allow undo");
        assert_eq!(step1.target_content, "v1");
        history.commit_undo();
        assert_eq!(history.undo_len(), 1);
        assert_eq!(history.redo_len(), 1);

        // Recording a new action after undo discards redo history
        history.record("v1", "v3", "new branch");
        assert!(!history.can_redo());
        assert_eq!(history.undo_len(), 2);

        let step_v3 = history.prepare_undo("v3").unwrap();
        assert_eq!(step_v3.target_content, "v1");
        history.commit_undo();

        let redo_v3 = history.prepare_redo("v1").unwrap();
        assert_eq!(redo_v3.target_content, "v3");
        history.commit_redo();
        assert_eq!(history.undo_len(), 2);
    }

    #[test]
    fn history_stack_detects_external_conflict_without_corrupting_stack() {
        let mut history = HistoryStack::new(5);
        history.record("v0", "v1", "move card");

        let err = history
            .prepare_undo("v1 edited externally")
            .expect_err("must detect external conflict");
        assert_eq!(err, HistoryError::ExternalModificationConflict);
        // Entry remains intact on the stack
        assert_eq!(history.undo_len(), 1);
    }

    #[test]
    fn history_stack_enforces_max_steps_and_ignores_noop() {
        let mut history = HistoryStack::new(2);
        history.record("v0", "v0", "no-op");
        assert_eq!(history.undo_len(), 0);

        history.record("v0", "v1", "step 1");
        history.record("v1", "v2", "step 2");
        history.record("v2", "v3", "step 3");

        assert_eq!(history.undo_len(), 2);
        let s1 = history.prepare_undo("v3").unwrap();
        assert_eq!(s1.target_content, "v2");
        history.commit_undo();

        let s2 = history.prepare_undo("v2").unwrap();
        assert_eq!(s2.target_content, "v1");
        history.commit_undo();

        assert_eq!(history.prepare_undo("v1"), Err(HistoryError::NothingToUndo));
    }

    proptest! {
        #[test]
        fn prop_undo_then_redo_roundtrip_preserves_state(
            states in prop::collection::vec(".*", 2..20)
        ) {
            let mut history = HistoryStack::new(50);
            let mut current = states[0].clone();

            for next in states.iter().skip(1) {
                history.record(current.clone(), next.clone(), "op");
                current = next.clone();
            }

            let final_state = current.clone();
            let mut undone_count = 0usize;

            while let Ok(step) = history.prepare_undo(&current) {
                current = step.target_content;
                history.commit_undo();
                undone_count += 1;
            }

            prop_assert_eq!(&current, &states[0]);

            let mut redone_count = 0usize;
            while let Ok(step) = history.prepare_redo(&current) {
                current = step.target_content;
                history.commit_redo();
                redone_count += 1;
            }

            prop_assert_eq!(undone_count, redone_count);
            prop_assert_eq!(current, final_state);
        }
    }
}
