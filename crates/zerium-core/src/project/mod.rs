//! Projects: authored models, editing, evaluation and persistence.

mod editing;
mod evaluation;
mod model;
pub mod persistence;

pub use editing::{
    AnimationStopEdit, AnimationTrackEdit, AnimationValuePlan, CoordinateEdits, CoordinateValue,
    EditContext, EditSession, ItemMoveEdit, ItemResizeEdit, PropertyReader, TimelineEditError,
    TimelineEditor, ValueEdit, ValueEditTarget,
};
pub use evaluation::{
    AudioCalculationDiagnostic, AudioClipId, AudioTimelineSnapshot, AudioTimelineSource,
    CalculationDiagnostic, CalculationFailure, EvaluatedAudioGain, RenderEvaluation,
    RenderPlacement, RenderPropertyTarget, RenderResultSettings, ResolvedRenderProperties,
    SampledProperties, SceneEvaluation, TimelineSnapshot,
};
pub use model::{
    AudioCodec, BeatGuide, EffectInstanceId, ExportBitDepth, ExportColorRange, ExportColorSettings,
    ExportColorSpace, ExportContainer, ExportSettings, ExportSettingsError, ItemId, LayerId,
    Pocket, PocketId, PocketTarget, ProjectId, ProjectResolution, ProjectSettingsError, SceneId,
    VideoCodec, animation,
    document::{ResizeEdge, ResizeMode},
    item::{
        BlendMode, EffectInstance, ItemCreation, ItemInterval, ItemSource, TimelineItem,
        TimelineItemKind,
    },
    properties::{ArrayEdit, PropertyAddress, PropertyOverride, ScalarAddress},
    scene::{
        SceneArgument, SceneArgumentNumericSettings, SceneCalculation, SceneCalculationInput,
        SceneDefinition, SceneValidationError, SceneVariable, SceneVariableEditError,
        SceneVariablePreset,
    },
};
pub(crate) use model::{
    TimelineProject, document::TimelineDocument, properties::Scalar, validate_scenes,
};
