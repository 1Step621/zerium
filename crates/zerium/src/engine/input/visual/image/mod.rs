//! Raster and vector images, including directories of numbered frames.
mod raster;
mod resize;
mod sequence;
mod svg;

pub(super) use self::{
    raster::RasterDecodeSession, sequence::SequenceDecodeSession, svg::SvgDecodeSession,
};
pub(in crate::engine::input) use self::{
    raster::probe as probe_raster,
    sequence::{directory_revision, probe as probe_sequence},
    svg::probe as probe_svg,
};
