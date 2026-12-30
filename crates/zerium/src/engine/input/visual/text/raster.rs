use std::sync::Arc;

use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, CacheKeyFlags, Color, Family, FontSystem, Metrics, Shaping,
    Stretch, Style, SwashCache, Weight, Wrap, fontdb,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::engine::{
    color::{linear_to_srgb, srgb_to_linear},
    input::{MediaError, RasterSize, VisualFrame},
};

use super::{FrameContext, TextSignature};

struct ResolvedFont<'a> {
    id: Option<fontdb::ID>,
    attrs: Attrs<'a>,
}

pub(super) fn rasterize(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    signature: &TextSignature,
    context: &FrameContext<'_>,
) -> Result<VisualFrame, MediaError> {
    context.check_cancelled()?;
    let [scale_x, scale_y] = signature.scale();
    let uniform_scale = scale_x.min(scale_y);
    let size @ RasterSize { width, height } = signature.size();
    size.check_allocation()?;
    let pixel_count = width as usize * height as usize;
    let mut coverage = vec![0_u8; pixel_count];
    let bounds = glyph_coverage(
        font_system,
        swash_cache,
        signature,
        size,
        uniform_scale,
        &mut coverage,
        context,
    )?;
    context.check_cancelled()?;
    // Allocate the shared frame directly to avoid copying the entire text box.
    let mut rgba: Arc<[u8]> = std::iter::repeat_n(0, pixel_count * 4).collect();
    if let Some(bounds) = bounds {
        colorize(
            &coverage,
            Arc::get_mut(&mut rgba).expect("new frame is uniquely owned"),
            size,
            bounds,
            signature,
            uniform_scale,
            context,
        )?;
    }
    Ok(VisualFrame::rgba(width, height, rgba))
}

struct InkBounds {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

/// Shape, align, and draw glyph coverage before applying fill and outline colors.
fn glyph_coverage(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    signature: &TextSignature,
    size: RasterSize,
    uniform_scale: f32,
    coverage: &mut [u8],
    context: &FrameContext<'_>,
) -> Result<Option<InkBounds>, MediaError> {
    let mut bounds = InkBounds {
        left: size.width as usize,
        top: size.height as usize,
        right: 0,
        bottom: 0,
    };
    let RasterSize { width, height } = size;
    let font_size = (signature.font_size * uniform_scale).max(1.);
    let line_height = (font_size * 1.2 + signature.line_spacing * uniform_scale).max(1.);
    let extra_line_height = line_height - font_size * 1.2;
    let letter_spacing_pixels = signature.letter_spacing * uniform_scale;
    let letter_spacing = letter_spacing_pixels / font_size;
    let metrics = Metrics::new(font_size, line_height);
    let mut buffer = Buffer::new(font_system, metrics);
    let weight = if signature.bold {
        Weight::BOLD
    } else {
        Weight::NORMAL
    };
    let style = if signature.italic {
        Style::Italic
    } else {
        Style::Normal
    };
    let fonts = signature
        .font_families
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("sans-serif"))
        .map(|family| resolve_font(font_system, family, weight, style, letter_spacing))
        .collect::<Vec<_>>();
    let attrs = &fonts[0].attrs;
    let font_runs = font_runs(font_system, &signature.content, &fonts, weight);
    context.check_cancelled()?;
    let alignment = match signature.horizontal_alignment {
        1 => Align::Center,
        2 => Align::Right,
        _ => Align::Left,
    };
    {
        let mut borrowed = buffer.borrow_with(font_system);
        // cosmic-text counts one trailing letter space in each line's width.
        borrowed.set_size(Some((width as f32 + letter_spacing_pixels).max(1.)), None);
        borrowed.set_wrap(Wrap::WordOrGlyph);
        if font_runs.is_empty() {
            borrowed.set_text(
                &signature.content,
                attrs,
                Shaping::Advanced,
                Some(alignment),
            );
        } else {
            borrowed.set_rich_text(
                font_runs.iter().map(|(range, family)| {
                    (
                        &signature.content[range.clone()],
                        fonts[*family].attrs.clone(),
                    )
                }),
                attrs,
                Shaping::Advanced,
                Some(alignment),
            );
        }
        borrowed.shape_until_scroll(false);
    }
    // Extra leading belongs between lines, not above or below the text block.
    let content_height = buffer
        .layout_runs()
        .last()
        .map_or(0., |run| run.line_top + run.line_height - extra_line_height);
    let remaining_height = (height as f32 - content_height).max(0.);
    let offset_y = match signature.vertical_alignment {
        1 => remaining_height / 2.,
        2 => remaining_height,
        _ => 0.,
    } - extra_line_height / 2.;

    for run in buffer.layout_runs() {
        let baseline = run.line_y + offset_y;
        for glyph in run.glyphs {
            context.check_cancelled()?;
            // LayoutGlyph::physical truncates the baseline. Quantize the final
            // position once, using Swash's upward-positive Y for the offset.
            let x = glyph.x + glyph.font_size * glyph.x_offset;
            let y = baseline + glyph.y - glyph.font_size * glyph.y_offset;
            let (key, origin_x, origin_y) = CacheKey::new(
                glyph.font_id,
                glyph.glyph_id,
                glyph.font_size,
                (x, -y),
                glyph.font_weight,
                glyph.cache_key_flags | CacheKeyFlags::DISABLE_HINTING,
            );
            swash_cache.with_pixels(
                font_system,
                key,
                Color::rgb(255, 255, 255),
                |dx, dy, color| {
                    let x = (origin_x + dx) as usize;
                    let y = (dy - origin_y) as usize;
                    if color.a() == 0 || x >= width as usize || y >= height as usize {
                        return;
                    }
                    bounds.left = bounds.left.min(x);
                    bounds.top = bounds.top.min(y);
                    bounds.right = bounds.right.max(x + 1);
                    bounds.bottom = bounds.bottom.max(y + 1);
                    let index = y * width as usize + x;
                    coverage[index] = coverage[index].max(color.a());
                },
            );
        }
    }
    Ok((bounds.right > 0).then_some(bounds))
}

fn font_family(name: &str) -> Family<'_> {
    match name.trim().to_ascii_lowercase().as_str() {
        "" | "sans-serif" | "sans serif" => Family::SansSerif,
        "serif" => Family::Serif,
        "monospace" => Family::Monospace,
        _ => Family::Name(name.trim()),
    }
}

fn resolve_font<'a>(
    font_system: &FontSystem,
    name: &'a str,
    requested_weight: Weight,
    style: Style,
    letter_spacing: f32,
) -> ResolvedFont<'a> {
    let family = font_family(name);
    let id = font_system.db().query(&fontdb::Query {
        families: &[family],
        weight: requested_weight,
        stretch: Stretch::Normal,
        style,
    });
    let resolved_weight = id
        .and_then(|id| font_system.db().face(id))
        .map_or(requested_weight, |face| face.weight);
    ResolvedFont {
        id,
        attrs: Attrs::new()
            .family(family)
            .weight(resolved_weight)
            .style(style)
            .letter_spacing(letter_spacing),
    }
}

fn font_runs(
    font_system: &mut FontSystem,
    text: &str,
    families: &[ResolvedFont<'_>],
    weight: Weight,
) -> Vec<(std::ops::Range<usize>, usize)> {
    if text.is_empty() || families.len() < 2 {
        return Vec::new();
    }
    let fonts = families
        .iter()
        .map(|family| family.id.and_then(|id| font_system.get_font(id, weight)))
        .collect::<Vec<_>>();
    let mut runs = Vec::new();
    let mut current_family = 0;
    let mut run_start = 0;
    for (index, grapheme) in text.grapheme_indices(true) {
        let family = fonts
            .iter()
            .position(|font| {
                font.as_ref()
                    .is_some_and(|font| font_supports(font, grapheme))
            })
            .unwrap_or(families.len() - 1);
        if index > run_start && family != current_family {
            runs.push((run_start..index, current_family));
            run_start = index;
        }
        current_family = family;
    }
    runs.push((run_start..text.len(), current_family));
    runs
}

fn font_supports(font: &cosmic_text::Font, grapheme: &str) -> bool {
    let charmap = font.as_swash().charmap();
    grapheme.chars().all(|character| {
        character.is_control()
            || (0x200c..=0x200d).contains(&(character as u32))
            || (0xfe00..=0xfe0f).contains(&(character as u32))
            || (0xe0100..=0xe01ef).contains(&(character as u32))
            || charmap.map(character) != 0
    })
}

fn outline_from_distance(
    source: impl Iterator<Item = u8> + Clone,
    width: usize,
    height: usize,
    origin: [usize; 2],
    radius: f32,
    context: &FrameContext<'_>,
) -> Result<Vec<u8>, MediaError> {
    context.check_cancelled()?;
    const INFINITY: f32 = 1.0e20;
    let mut distances = source
        .clone()
        .map(|alpha| {
            if alpha == 0 {
                INFINITY
            } else {
                let edge_offset = 1. - f32::from(alpha) / 255.;
                edge_offset * edge_offset
            }
        })
        .collect::<Vec<_>>();
    let scratch_len = width.max(height);
    let mut line = vec![INFINITY; scratch_len];
    let mut transformed = vec![INFINITY; scratch_len];
    let mut sites = vec![0_usize; scratch_len];
    let mut boundaries = vec![0_f32; scratch_len + 1];

    for x in 0..width {
        context.check_cancelled()?;
        for y in 0..height {
            line[y] = distances[y * width + x];
        }
        distance_transform_1d(
            &line[..height],
            &mut transformed[..height],
            &mut sites[..height],
            &mut boundaries[..=height],
            origin[1],
        );
        for y in 0..height {
            distances[y * width + x] = transformed[y];
        }
    }
    for y in 0..height {
        context.check_cancelled()?;
        let row = y * width..(y + 1) * width;
        line[..width].copy_from_slice(&distances[row.clone()]);
        distance_transform_1d(
            &line[..width],
            &mut distances[row],
            &mut sites[..width],
            &mut boundaries[..=width],
            origin[0],
        );
    }

    Ok(distances
        .into_iter()
        .zip(source)
        .map(|(distance_squared, source_alpha)| {
            let distance = distance_squared.sqrt();
            let coverage = (radius + 1. - distance).clamp(0., 1.);
            ((coverage * 255.).round() as u8).max(source_alpha)
        })
        .collect())
}

fn distance_transform_1d(
    source: &[f32],
    output: &mut [f32],
    sites: &mut [usize],
    boundaries: &mut [f32],
    origin: usize,
) {
    const INFINITY: f32 = 1.0e20;
    let Some(first) = source.iter().position(|value| *value < INFINITY) else {
        output.fill(INFINITY);
        return;
    };

    let mut envelope_end = 0;
    sites[0] = first;
    boundaries[0] = f32::NEG_INFINITY;
    boundaries[1] = f32::INFINITY;

    // Preserve rounding at equidistant pixels when cropping the mask.
    let squared_position = |i: usize| ((i + origin) * (i + origin)) as f32;
    for site in first + 1..source.len() {
        if source[site] >= INFINITY {
            continue;
        }
        let mut intersection;
        loop {
            let previous = sites[envelope_end];
            intersection = ((source[site] + squared_position(site))
                - (source[previous] + squared_position(previous)))
                / (2. * (site - previous) as f32);
            if intersection > boundaries[envelope_end] || envelope_end == 0 {
                break;
            }
            envelope_end -= 1;
        }
        envelope_end += 1;
        sites[envelope_end] = site;
        boundaries[envelope_end] = intersection;
        boundaries[envelope_end + 1] = f32::INFINITY;
    }

    let mut envelope = 0;
    for (position, output) in output.iter_mut().enumerate() {
        while boundaries[envelope + 1] < (position + origin) as f32 {
            envelope += 1;
        }
        let delta = position.abs_diff(sites[envelope]);
        *output = (delta * delta) as f32 + source[sites[envelope]];
    }
}

fn colorize(
    coverage: &[u8],
    rgba: &mut [u8],
    size: RasterSize,
    bounds: InkBounds,
    signature: &TextSignature,
    scale: f32,
    context: &FrameContext<'_>,
) -> Result<(), MediaError> {
    let stride = size.width as usize;
    let color = signature.color;
    let outline_color = signature.outline_color;
    let radius = if outline_color[3] > 0. {
        (signature.outline_width * scale).clamp(0., 64.)
    } else {
        0.
    };
    // Include the antialiased outer edge, clipped to the original text box.
    let pad = radius.ceil() as usize;
    let left = bounds.left.saturating_sub(pad);
    let top = bounds.top.saturating_sub(pad);
    let width = (bounds.right + pad).min(stride) - left;
    let height = (bounds.bottom + pad).min(size.height as usize) - top;
    let rows = (top..top + height).map(|y| y * stride + left);
    let outline = (radius > 0.)
        .then(|| {
            let fill = rows
                .clone()
                .flat_map(|start| coverage[start..start + width].iter().copied());
            outline_from_distance(fill, width, height, [left, top], radius, context)
        })
        .transpose()?;

    let blend = text_blender(color, outline_color);
    // A fill mask has only 256 possible values. With an outline, every
    // covered glyph pixel lies over a solid stroke for radii of at least 1px.
    let base = if outline.is_some() { 255 } else { 0 };
    let palette: [[u8; 4]; 256] = std::array::from_fn(|i| blend(i as u8, base));
    let (rgba, _) = rgba.as_chunks_mut::<4>();
    for (y, start) in rows.enumerate() {
        context.check_cancelled()?;
        let pixels = rgba[start..start + width].iter_mut();
        let fill = &coverage[start..start + width];
        if let Some(outline) = &outline {
            let stroke = &outline[y * width..(y + 1) * width];
            for ((pixel, &alpha), &edge) in pixels.zip(fill).zip(stroke) {
                if edge == 255 {
                    *pixel = palette[alpha as usize];
                } else if edge != 0 {
                    *pixel = blend(alpha, edge);
                }
            }
        } else {
            for (pixel, &alpha) in pixels.zip(fill) {
                *pixel = palette[alpha as usize];
            }
        }
    }
    Ok(())
}

fn text_blender(color: [f32; 4], outline_color: [f32; 4]) -> impl Fn(u8, u8) -> [u8; 4] {
    let fill_rgb = [
        srgb_to_linear(color[0]),
        srgb_to_linear(color[1]),
        srgb_to_linear(color[2]),
    ];
    let fill_opacity = color[3].clamp(0., 1.);
    let outline_rgb = [
        srgb_to_linear(outline_color[0]),
        srgb_to_linear(outline_color[1]),
        srgb_to_linear(outline_color[2]),
    ];
    let outline_opacity = outline_color[3].clamp(0., 1.);
    move |fill: u8, outline: u8| {
        let fill_alpha = fill as f32 / 255. * fill_opacity;
        let outline_alpha = outline as f32 / 255. * outline_opacity;
        let behind_alpha = outline_alpha * (1. - fill_alpha);
        let alpha = fill_alpha + behind_alpha;
        let rgb = if alpha > 0. {
            [
                (fill_rgb[0] * fill_alpha + outline_rgb[0] * behind_alpha) / alpha,
                (fill_rgb[1] * fill_alpha + outline_rgb[1] * behind_alpha) / alpha,
                (fill_rgb[2] * fill_alpha + outline_rgb[2] * behind_alpha) / alpha,
            ]
        } else {
            [0.; 3]
        };
        let [r, g, b] = rgb.map(|c| (linear_to_srgb(c).clamp(0., 1.) * 255.).round() as u8);
        [r, g, b, (alpha * 255.).round() as u8]
    }
}
