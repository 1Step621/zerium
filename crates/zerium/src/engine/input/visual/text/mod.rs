use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

use cosmic_text::{FontSystem, SwashCache};
use zerium_core::{
    plugin::{MAX_DECIMAL_PLACES, TextStyle, TextureInput},
    project::{ProjectResolution, SampledProperties},
    property::{PropertyCoord, ScalarValue},
};

use super::{DecodedFrame, FrameContext, RasterSize, VisualFrame};
use crate::engine::input::MediaError;

mod raster;

const GLYPH_CACHE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub(crate) struct TextSignature {
    content: String,
    font_families: Vec<String>,
    font_size: f32,
    letter_spacing: f32,
    line_spacing: f32,
    color: [f32; 4],
    outline_width: f32,
    outline_color: [f32; 4],
    bold: bool,
    italic: bool,
    horizontal_alignment: u32,
    vertical_alignment: u32,
    box_size: [f32; 2],
    target_size: RasterSize,
    composition_size: ProjectResolution,
}

#[derive(Default)]
pub(super) struct TextProducer {
    rasterizer: Option<Box<TextRasterizer>>,
}

impl TextProducer {
    pub(super) fn produce(
        &mut self,
        signature: &TextSignature,
        context: &FrameContext<'_>,
    ) -> Result<DecodedFrame, MediaError> {
        context.still(|| {
            self.rasterizer
                .get_or_insert_with(|| Box::new(TextRasterizer::new()))
                .render(signature, context)
        })
    }
}

struct TextRasterizer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl TextRasterizer {
    fn new() -> Self {
        Self {
            font_system: gpui::new_font_system_with_locale(crate::i18n::locale()),
            swash_cache: SwashCache::new(),
        }
    }

    fn render(
        &mut self,
        signature: &TextSignature,
        context: &FrameContext<'_>,
    ) -> Result<Arc<VisualFrame>, MediaError> {
        let frame = raster::rasterize(
            &mut self.font_system,
            &mut self.swash_cache,
            signature,
            context,
        );
        // Font-size animation creates a distinct raster for every glyph size.
        // Bound that cache separately from the completed text images.
        let mut remaining = GLYPH_CACHE_BYTES;
        self.swash_cache.image_cache.retain(|_, image| {
            let bytes = size_of::<cosmic_text::CacheKey>()
                + size_of::<Option<cosmic_text::SwashImage>>()
                + image.as_ref().map_or(0, |image| image.data.len());
            if bytes > remaining {
                return false;
            }
            remaining -= bytes;
            true
        });
        frame.map(Arc::new)
    }
}

impl TextSignature {
    fn scale(&self) -> [f32; 2] {
        [
            self.target_size.width as f32 / self.composition_size.width() as f32,
            self.target_size.height as f32 / self.composition_size.height() as f32,
        ]
    }

    pub(super) fn size(&self) -> RasterSize {
        let [x, y] = self.scale();
        RasterSize {
            width: (self.box_size[0].max(1.) * x).ceil() as u32,
            height: (self.box_size[1].max(1.) * y).ceil() as u32,
        }
    }

    pub(super) fn new(
        capability: &TextureInput,
        properties: &SampledProperties,
        label: &str,
        target_size: RasterSize,
        composition_size: ProjectResolution,
    ) -> Result<Self, MediaError> {
        let missing =
            || MediaError::InvalidInput(format!("text source '{label}' has invalid properties"));
        let TextStyle {
            size,
            font_family,
            font_size,
            letter_spacing,
            line_spacing,
            color,
            outline_width,
            outline_color,
            bold,
            italic,
            horizontal_alignment,
            vertical_alignment,
        } = capability.text_style().ok_or_else(missing)?;
        let property = |id: &str| properties.get(id);
        let string_array = |id: &str| {
            properties
                .scalar_array(id)?
                .into_iter()
                .map(|value| value.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        };
        let pair = |id: &str| {
            let component = |index| {
                let coord = PropertyCoord::new(0, index);
                Some(properties.get_at(id, coord)?.as_number()? as f32)
            };
            Some([component(0)?, component(1)?])
        };
        let content = match capability {
            TextureInput::Text { text, .. } => property(text)
                .and_then(ScalarValue::as_str)
                .ok_or_else(missing)?
                .to_owned(),
            TextureInput::Number {
                value,
                decimal_places,
                ..
            } => {
                let value = property(value)
                    .and_then(ScalarValue::as_number)
                    .ok_or_else(missing)?;
                let precision = property(decimal_places)
                    .and_then(ScalarValue::as_u32)
                    .filter(|precision| *precision <= MAX_DECIMAL_PLACES)
                    .ok_or_else(missing)? as usize;
                format!("{value:.precision$}")
            }
            _ => return Err(missing()),
        };
        let signature = Self {
            content,
            font_families: string_array(font_family).ok_or_else(missing)?,
            font_size: property(font_size)
                .and_then(ScalarValue::as_f32)
                .ok_or_else(missing)?,
            letter_spacing: property(letter_spacing)
                .and_then(ScalarValue::as_f32)
                .ok_or_else(missing)?,
            line_spacing: property(line_spacing)
                .and_then(ScalarValue::as_f32)
                .ok_or_else(missing)?,
            color: property(color)
                .and_then(ScalarValue::as_color)
                .ok_or_else(missing)?,
            outline_width: property(outline_width)
                .and_then(ScalarValue::as_f32)
                .ok_or_else(missing)?,
            outline_color: property(outline_color)
                .and_then(ScalarValue::as_color)
                .ok_or_else(missing)?,
            bold: property(bold)
                .and_then(ScalarValue::as_bool)
                .ok_or_else(missing)?,
            italic: property(italic)
                .and_then(ScalarValue::as_bool)
                .ok_or_else(missing)?,
            horizontal_alignment: property(horizontal_alignment)
                .and_then(ScalarValue::as_enum)
                .ok_or_else(missing)?,
            vertical_alignment: property(vertical_alignment)
                .and_then(ScalarValue::as_enum)
                .ok_or_else(missing)?,
            box_size: pair(size).ok_or_else(missing)?,
            target_size,
            composition_size,
        };
        if signature
            .scalars()
            .into_iter()
            .any(|value| !value.is_finite())
        {
            return Err(missing());
        }
        Ok(signature)
    }

    fn scalars(&self) -> [f32; 14] {
        [
            self.font_size,
            self.letter_spacing,
            self.line_spacing,
            self.outline_width,
            self.color[0],
            self.color[1],
            self.color[2],
            self.color[3],
            self.outline_color[0],
            self.outline_color[1],
            self.outline_color[2],
            self.outline_color[3],
            self.box_size[0],
            self.box_size[1],
        ]
    }
}

// Construction rejects nonfinite values. Hashing canonicalizes signed zero,
// matching the numeric equality used by the raster signature.
impl Eq for TextSignature {}

impl Hash for TextSignature {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let Self {
            content,
            font_families,
            font_size: _,
            letter_spacing: _,
            line_spacing: _,
            color: _,
            outline_width: _,
            outline_color: _,
            bold,
            italic,
            horizontal_alignment,
            vertical_alignment,
            box_size: _,
            target_size,
            composition_size,
        } = self;
        content.hash(state);
        font_families.hash(state);
        for value in self.scalars() {
            (if value == 0. { 0 } else { value.to_bits() }).hash(state);
        }
        bold.hash(state);
        italic.hash(state);
        horizontal_alignment.hash(state);
        vertical_alignment.hash(state);
        target_size.hash(state);
        composition_size.hash(state);
    }
}
