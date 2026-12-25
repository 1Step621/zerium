//! Text files are parsed off the UI thread. Resolve times only when inserting
//! into the current scene, using its frame rate for both ends of each cue.
use std::{ops::Range, path::Path, time::Duration};

use rust_i18n::t;
use zerium_core::{
    project::{ItemCreation, PropertyOverride},
    property::ScalarValue,
    time::{Frame, FrameRate, Time},
};

pub(crate) enum TextImport {
    Lines(Vec<String>),
    Subtitles(Vec<(Range<Time>, String)>),
}

impl TextImport {
    pub(crate) const EXTENSIONS: &[&str] = &["txt", "srt", "TXT", "SRT"];

    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Err(t!("text_placement.empty").to_string());
        }
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
        {
            parse_srt(text).map(Self::Subtitles)
        } else {
            Ok(Self::Lines(
                text.lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(str::to_owned)
                    .collect(),
            ))
        }
    }

    pub(crate) fn into_items(
        self,
        rate: FrameRate,
        append_at: Frame,
        property: &str,
        defaults: &[PropertyOverride],
    ) -> Vec<ItemCreation> {
        let item = |start, duration, text| {
            let mut overrides = defaults.to_vec();
            overrides.push(PropertyOverride::new(
                property.to_owned(),
                vec![vec![ScalarValue::String(text)]],
            ));
            ItemCreation {
                start,
                duration: Some(duration),
                overrides,
            }
        };
        match self {
            Self::Lines(lines) => {
                let duration = rate.duration_in_frames(Time::from(Duration::from_secs(3)));
                lines
                    .into_iter()
                    .enumerate()
                    .map(|(i, line)| item(append_at + duration * i as i128, duration, line))
                    .collect()
            }
            Self::Subtitles(cues) => cues
                .into_iter()
                .map(|(time, text)| {
                    let start = time.start.nearest_frame(rate);
                    let end = time.end.nearest_frame(rate);
                    item(start, (end - start).max(Frame::ONE), text)
                })
                .collect(),
        }
    }
}

fn parse_srt(text: &str) -> Result<Vec<(Range<Time>, String)>, String> {
    let lines = text.lines().collect::<Vec<_>>();
    lines
        .split(|line| line.trim().is_empty())
        .filter(|block| !block.is_empty())
        .enumerate()
        .map(|(index, block)| {
            parse_cue(block)
                .ok_or_else(|| t!("text_placement.invalid_srt", cue = index + 1).to_string())
        })
        .collect()
}

fn parse_cue(block: &[&str]) -> Option<(Range<Time>, String)> {
    // A sequence number is optional and never determines the item's position.
    let (timing, body) = match block {
        [id, timing, body @ ..] if id.trim().bytes().all(|b| b.is_ascii_digit()) => (timing, body),
        [timing, body @ ..] => (timing, body),
        [] => return None,
    };
    let time = cue_time(timing)?;
    // A second timing line means the separator between cues is missing.
    if time.is_empty() || body.is_empty() || body.iter().any(|line| cue_time(line).is_some()) {
        return None;
    }
    Some((time, body.join("\n")))
}

fn cue_time(line: &str) -> Option<Range<Time>> {
    let (start, end) = line.split_once("-->")?;
    let start = timestamp(start.trim())?;
    let end = timestamp(end.trim())?;
    Some(start..end)
}

fn timestamp(value: &str) -> Option<Time> {
    let (hours, rest) = value.split_once(':')?;
    let (minutes, rest) = rest.split_once(':')?;
    let (seconds, millis) = rest.split_once([',', '.'])?;
    if minutes.len() != 2 || seconds.len() != 2 || millis.len() != 3 {
        return None;
    }
    let number = |field: &str| {
        if !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        field.parse::<u32>().ok().map(u64::from)
    };
    let hours = number(hours)?;
    let minutes = number(minutes)?;
    let seconds = number(seconds)?;
    let millis = number(millis)?;
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    Some(Time::from(Duration::from_millis(
        ((hours * 60 + minutes) * 60 + seconds) * 1000 + millis,
    )))
}
