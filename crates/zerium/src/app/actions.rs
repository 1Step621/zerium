gpui::actions!(
    zerium,
    [
        DeleteSelectedItem,
        CopySelectedItems,
        CutSelectedItems,
        PasteItems,
        SplitSelectedItems,
        StampPlacement,
        TogglePlayback,
        TogglePlaybackInPlace,
        PreviousFrame,
        NextFrame,
        Undo,
        Redo,
        NewProject,
        OpenProject,
        SaveProject,
        SaveProjectAs,
        SaveSceneFile,
        OpenProjectSettings,
        OpenSettings,
        OpenSceneLibrary,
        OpenExportDialog,
        ExportSelectedRange,
        OpenLogFolder,
        OpenAboutDialog,
        OpenItemPicker,
        OpenEffectPicker,
        HidePreviewOverlay
    ]
);

#[derive(Clone, Default, gpui::Action, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = zerium, no_json)]
pub(crate) struct ImportScene {
    pub(crate) path: Option<std::path::PathBuf>,
}

#[derive(Clone, gpui::Action, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = zerium, no_json)]
pub(crate) struct OpenPlacement {
    pub(crate) kind: PlacementKind,
    pub(crate) layer: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub(crate) enum PlacementKind {
    Text,
    Audio,
}

/// Default shortcuts share the action definitions and their UI contexts.
pub(crate) fn bind_keys(cx: &mut gpui::App) {
    use gpui::KeyBinding;

    use crate::ui::workspace::{WORKSPACE_KEY_CONTEXT, WORKSPACE_SHORTCUT_KEY_CONTEXT};
    cx.bind_keys([
        KeyBinding::new(
            "secondary-c",
            CopySelectedItems,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "secondary-x",
            CutSelectedItems,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "secondary-v",
            PasteItems,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "delete",
            DeleteSelectedItem,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "space",
            TogglePlayback,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "shift-space",
            TogglePlaybackInPlace,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new("left", PreviousFrame, Some(WORKSPACE_SHORTCUT_KEY_CONTEXT)),
        KeyBinding::new("right", NextFrame, Some(WORKSPACE_SHORTCUT_KEY_CONTEXT)),
        KeyBinding::new("secondary-z", Undo, Some(WORKSPACE_SHORTCUT_KEY_CONTEXT)),
        KeyBinding::new(
            "secondary-shift-z",
            Redo,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new("secondary-y", Redo, Some(WORKSPACE_SHORTCUT_KEY_CONTEXT)),
        KeyBinding::new(
            "secondary-shift-e",
            OpenExportDialog,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new("i", OpenItemPicker, Some(WORKSPACE_SHORTCUT_KEY_CONTEXT)),
        KeyBinding::new("e", OpenEffectPicker, Some(WORKSPACE_SHORTCUT_KEY_CONTEXT)),
        KeyBinding::new(
            "secondary-enter",
            StampPlacement,
            Some("PlacementTiming || (PlacementTiming > Input)"),
        ),
        KeyBinding::new(
            "s",
            SplitSelectedItems,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new(
            "h",
            HidePreviewOverlay,
            Some(WORKSPACE_SHORTCUT_KEY_CONTEXT),
        ),
        KeyBinding::new("secondary-n", NewProject, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new("secondary-o", OpenProject, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new("secondary-s", SaveProject, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new("secondary-,", OpenSettings, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(
            "secondary-shift-s",
            SaveProjectAs,
            Some(WORKSPACE_KEY_CONTEXT),
        ),
    ]);
}
