use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use gpui::{AppContext, Entity};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ProjectSessionId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ProjectActivity {
    Import,
    SelectFile,
    Save,
    Load,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ProjectOperation(u64);

pub(crate) struct ProjectSession {
    id: ProjectSessionId,
    path: Option<PathBuf>,
    saved_revision: u64,
    next_operation: u64,
    operations: HashMap<ProjectOperation, ProjectActivity>,
}

impl Default for ProjectSession {
    fn default() -> Self {
        Self {
            id: ProjectSessionId(1),
            path: None,
            saved_revision: 0,
            next_operation: 1,
            operations: HashMap::new(),
        }
    }
}

impl ProjectSession {
    pub(crate) fn id(&self) -> ProjectSessionId {
        self.id
    }

    pub(crate) fn is_current(&self, id: ProjectSessionId) -> bool {
        self.id == id
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(super) fn is_dirty(&self, revision: u64) -> bool {
        revision != self.saved_revision
    }

    pub(super) fn mark_saved(&mut self, path: Option<PathBuf>, revision: u64) {
        self.saved_revision = revision;
        self.path = path.map(|path| std::path::absolute(&path).unwrap_or(path));
    }

    pub(super) fn advance(&mut self, path: Option<PathBuf>, revision: u64) {
        self.mark_saved(path, revision);
        self.id = ProjectSessionId(
            self.id
                .0
                .checked_add(1)
                .expect("project session IDs exhausted"),
        );
        self.operations.clear();
    }

    pub(crate) fn operation_is_current(&self, operation: ProjectOperation) -> bool {
        self.operations.contains_key(&operation)
    }

    pub(super) fn busy_activities(&self) -> BTreeSet<ProjectActivity> {
        self.operations.values().copied().collect()
    }
}

/// Registration and observer notifications are one operation, including for
/// completions arriving after the project has been replaced.
pub(crate) trait ProjectSessionEntityExt {
    fn begin_operation(
        &self,
        cx: &mut impl AppContext,
        activity: ProjectActivity,
    ) -> ProjectOperation;
    fn finish_operation(&self, cx: &mut impl AppContext, operation: ProjectOperation) -> bool;
}

impl ProjectSessionEntityExt for Entity<ProjectSession> {
    fn begin_operation(
        &self,
        cx: &mut impl AppContext,
        activity: ProjectActivity,
    ) -> ProjectOperation {
        self.update(cx, |session, cx| {
            // IDs must never repeat across project replacements.
            let operation = ProjectOperation(session.next_operation);
            session.next_operation = session
                .next_operation
                .checked_add(1)
                .expect("project operation IDs exhausted");
            session.operations.insert(operation, activity);
            cx.notify();
            operation
        })
    }

    fn finish_operation(&self, cx: &mut impl AppContext, operation: ProjectOperation) -> bool {
        self.update(cx, |session, cx| {
            if session.operations.remove(&operation).is_none() {
                return false;
            }
            cx.notify();
            true
        })
    }
}
