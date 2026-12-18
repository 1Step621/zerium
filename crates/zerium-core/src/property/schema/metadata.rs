//! Presentation metadata for property controls.

use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    localized_text::LocalizedText,
    property::{ScalarPropertyType, SchemaError},
};

fn is_one(value: &f32) -> bool {
    *value == 1.
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextEditor {
    #[default]
    #[serde(skip)]
    SingleLine,
    MultiLine,
    FontFamily,
}

impl TextEditor {
    fn is_default(&self) -> bool {
        *self == Self::SingleLine
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct PropertyUi {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<LocalizedText>,
    #[serde(skip_serializing_if = "String::is_empty")]
    unit: String,
    #[serde(skip_serializing_if = "is_one")]
    step: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    drag_step: Option<f32>,
    #[serde(skip_serializing_if = "TextEditor::is_default")]
    editor: TextEditor,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    extensions: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    directory: bool,
}

impl Default for PropertyUi {
    fn default() -> Self {
        Self {
            label: None,
            unit: String::new(),
            step: 1.,
            drag_step: None,
            editor: TextEditor::default(),
            extensions: Vec::new(),
            directory: false,
        }
    }
}

impl PropertyUi {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Suggested file extensions for selection and automatic import routing.
    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }

    pub fn matches_file(&self, path: &Path) -> bool {
        !self.directory
            && (self.extensions.is_empty()
                || path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        self.extensions
                            .iter()
                            .any(|allowed| allowed.eq_ignore_ascii_case(extension))
                    }))
    }

    pub const fn selects_directory(&self) -> bool {
        self.directory
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_ref().map(LocalizedText::resolve)
    }

    pub fn unit(&self) -> &str {
        &self.unit
    }

    pub const fn step(&self) -> f32 {
        self.step
    }

    pub const fn drag_step(&self) -> Option<f32> {
        self.drag_step
    }

    pub const fn editor(&self) -> TextEditor {
        self.editor
    }

    pub(crate) fn validate(&self, ty: &ScalarPropertyType) -> Result<(), SchemaError> {
        if self
            .drag_step
            .is_some_and(|step| !step.is_finite() || step <= 0.)
        {
            return Err(SchemaError::InvalidDragStep);
        }
        if !self.step.is_finite() || self.step <= 0. {
            return Err(SchemaError::InvalidStep);
        }
        if self.label.as_ref().is_some_and(LocalizedText::is_empty) {
            return Err(SchemaError::EmptyUiLabel);
        }
        if !self.editor.is_default() && *ty != ScalarPropertyType::String {
            return Err(SchemaError::EditorType);
        }
        let mut seen = HashSet::new();
        if self.directory && (*ty != ScalarPropertyType::File || !self.extensions.is_empty()) {
            return Err(SchemaError::DirectoryType);
        }
        if !self.extensions.is_empty()
            && (*ty != ScalarPropertyType::File
                || !self.extensions.iter().all(|extension| {
                    !extension.is_empty()
                        && extension
                            .bytes()
                            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
                        && seen.insert(extension)
                }))
        {
            return Err(SchemaError::InvalidExtensions);
        }

        Ok(())
    }
}
