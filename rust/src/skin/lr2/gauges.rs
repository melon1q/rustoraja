use super::loader::Values;
use crate::play::SkinGauge;
use crate::skin::object::{Animation, Digits, Frame};
use crate::skin::property::TimerProperty;

/// Expand each LR2 animation frame into the 36 regions used by SkinGauge.
fn expand(frame: &[Frame], extended: bool) -> Digits {
    let mut images = vec![None; 36];
    let mappings = match (extended, frame.len()) {
        (false, 4) => vec![vec![0, 4], vec![1, 5], vec![2], vec![3]],
        (false, 6) => (0..6).map(|i| vec![i]).collect(),
        (true, 8) => vec![
            vec![0, 4],
            vec![1, 5],
            vec![2],
            vec![3],
            vec![24, 28],
            vec![25, 29],
            vec![26],
            vec![27],
        ],
        (true, 12) => vec![
            vec![0],
            vec![1],
            vec![2],
            vec![3],
            vec![24],
            vec![25],
            vec![26],
            vec![27],
            vec![4],
            vec![5],
            vec![28],
            vec![29],
        ],
        _ => return Digits::from(images),
    };
    for (source, targets) in frame.iter().zip(mappings) {
        for target in targets {
            let groups = if target < 6 && extended {
                4
            } else if extended {
                2
            } else {
                6
            };
            for group in 0..groups {
                images[target + group * 6] = source.clone();
            }
        }
    }
    Digits::from(images)
}

pub(super) fn gauge(
    v: &Values,
    regions: Vec<Frame>,
    extended: bool,
    popn: bool,
) -> Option<SkinGauge> {
    let base = if extended { 8 } else { 4 };
    let special = if extended { 12 } else { 6 };
    let size = if v[14] == 3 && regions.len() % special == 0 {
        special
    } else {
        base
    };
    let frames = regions
        .chunks_exact(size)
        .map(|frame| expand(frame, extended))
        .collect::<Vec<_>>();
    if frames.is_empty() {
        return None;
    }
    let (parts, kind, range, duration) = if v[13] == 0 {
        (if popn { 24 } else { 50 }, 0, if popn { 0 } else { 3 }, 33)
    } else {
        (v[13], v[14], v[15], v[16])
    };
    if parts <= 0 {
        return None;
    }
    let mut gauge = SkinGauge::new(
        Animation::new(frames, TimerProperty::from_id(v[10]), v[9]),
        parts,
        kind,
        range,
        duration,
    );
    gauge.start_time = v[17].into();
    gauge.end_time = v[18].into();
    gauge.player = usize::try_from(v[1]).unwrap_or(0);
    Some(gauge)
}
