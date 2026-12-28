use crate::bms::model::Mode;
use crate::graphics::Rectangle;
use crate::play::{LaneSource, SkinNote};
use crate::skin::object::{
    Animation, Conditions, DestinationEntry, Frame, Reference, SkinImage, SkinObject, SkinSource,
};

/// LR2 uses 0/10 for scratches and 1-9/11-19 for the regular keys.
fn lane(mode: Mode, id: i32) -> Option<usize> {
    let id = usize::try_from(id).ok()?;
    if id % 10 == 0 {
        return mode.scratch_key().get(id / 10).copied();
    }
    let player = id / 10;
    let key = id % 10 - 1;
    let count = (mode.key() - mode.scratch_key().len()) / mode.player();
    (player < mode.player() && key < count).then_some(player * (mode.key() / mode.player()) + key)
}

fn animated(source: &Option<SkinSource>) -> Option<SkinSource> {
    match source.as_ref()? {
        SkinSource::Images(images) => Some(SkinSource::Images(images.clone())),
        _ => None,
    }
}

pub(super) struct PlayObjects {
    mode: Mode,
    lanes: Vec<LaneSource>,
    present: Vec<bool>,
    pub lines: [Option<SkinImage>; 8],
    pub groups: Vec<Rectangle>,
    pub note_index: Option<usize>,
    pub offsets: Vec<i32>,
    missed_note_y: Option<i32>,
    pub lane_cover: Option<usize>,
    pub line_defaults: [Option<(DestinationEntry, Conditions, Vec<i32>)>; 2],
}

impl PlayObjects {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            lanes: (0..mode.key()).map(|_| LaneSource::default()).collect(),
            present: vec![false; mode.key()],
            lines: std::array::from_fn(|_| None),
            groups: vec![Rectangle::default(); mode.player()],
            note_index: None,
            offsets: Vec::new(),
            missed_note_y: None,
            lane_cover: None,
            line_defaults: std::array::from_fn(|_| None),
        }
    }

    pub fn source(&mut self, command: &str, id: i32, source: Animation<Frame>) {
        let Some(lane) = lane(self.mode, id) else {
            return;
        };
        let lane = &mut self.lanes[lane];
        let animation = || Some(SkinSource::Images(source.clone()));
        let static_image = || Some(SkinSource::images(source.frames.to_vec(), None, 0));
        let targets: &mut [Option<SkinSource>] = match command {
            "#SRC_NOTE" => std::slice::from_mut(&mut lane.note),
            "#SRC_MINE" => std::slice::from_mut(&mut lane.mine),
            "#SRC_LN_END" => &mut lane.long[0..1],
            "#SRC_LN_START" => &mut lane.long[1..2],
            "#SRC_LN_BODY_ACTIVE" => &mut lane.long[2..3],
            "#SRC_LN_BODY_INACTIVE" => &mut lane.long[3..4],
            "#SRC_HCN_END" => &mut lane.long[4..5],
            "#SRC_HCN_START" => &mut lane.long[5..6],
            "#SRC_HCN_BODY_ACTIVE" => &mut lane.long[6..7],
            "#SRC_HCN_BODY_INACTIVE" => &mut lane.long[7..8],
            // The Java loader uses the reactive image in slot 8 and damage in slot 9.
            "#SRC_HCN_REACTIVE" => &mut lane.long[8..9],
            "#SRC_HCN_DAMAGE" => &mut lane.long[9..10],
            "#SRC_LN_BODY" => {
                if lane.long[3].is_none() {
                    lane.long[3] = static_image();
                }
                &mut lane.long[2..3]
            }
            "#SRC_HCN_BODY" => {
                if lane.long[7].is_none() {
                    lane.long[7] = static_image();
                }
                &mut lane.long[6..7]
            }
            _ => return,
        };
        for target in targets {
            if target.is_none() {
                *target = animation();
            }
        }
    }

    pub fn place_lane(&mut self, id: i32, region: Rectangle, scale: f32) -> bool {
        let Some(index) = lane(self.mode, id) else {
            return false;
        };
        if !self.present[index] {
            self.present[index] = true;
            self.lanes[index].region = region;
            self.lanes[index].scale = scale;
        }
        true
    }

    pub fn missed_note(&mut self, y: f32) {
        self.missed_note_y = Some((y - self.lanes.first().map_or(0.0, |lane| lane.scale)) as i32);
    }

    pub fn cover_position(&mut self, y: f32, height: f32) {
        if y > 0.0 {
            for lane in &mut self.lanes {
                lane.region.height -= height - y;
            }
        }
    }

    pub fn finish(mut self, width: f32) -> SkinNote {
        // As in Java, fall back to LN images when the HCN set was omitted.
        for (target, fallback) in [(4, 0), (5, 1), (7, 3), (6, 2), (9, 7), (8, 6)] {
            if self
                .lanes
                .first()
                .is_none_or(|lane| lane.long[target].is_none())
            {
                for lane in &mut self.lanes {
                    lane.long[target] = animated(&lane.long[fallback]);
                }
            }
        }
        for lane in &mut self.lanes {
            lane.missed_note_y = self.missed_note_y;
        }
        for (side, default) in self
            .line_defaults
            .into_iter()
            .enumerate()
            .take(self.mode.player())
        {
            let Some((entry, conditions, offsets)) = default else {
                continue;
            };
            for (index, height, color) in [
                (side + 2, 2.0, [0, 192, 0, 255]),
                (side + 4, 2.0, [192, 192, 0, 255]),
                (side + 6, 1.0, [64, 192, 192, 255]),
            ] {
                if self.lines[index].is_none() {
                    let mut image = SkinImage::from(SkinSource::Reference(Reference::White));
                    let mut entry = entry.clone();
                    entry.area.height *= height;
                    entry.color = color;
                    let placement = image.placement_mut();
                    placement.add_destination(entry);
                    placement.set_conditions(conditions.clone());
                    placement.set_offset_ids(&offsets);
                    self.lines[index] = Some(image);
                }
            }
        }
        let mut object = SkinNote::new(self.lanes, width);
        object.groups = self.groups;
        let count = self.mode.player();
        object.lines.section = self.lines[0..count].iter_mut().map(Option::take).collect();
        object.lines.bpm = self.lines[2..2 + count]
            .iter_mut()
            .map(Option::take)
            .collect();
        object.lines.stop = self.lines[4..4 + count]
            .iter_mut()
            .map(Option::take)
            .collect();
        object.lines.time = self.lines[6..6 + count]
            .iter_mut()
            .map(Option::take)
            .collect();
        object.placement_mut().set_offset_ids(&self.offsets);
        object
    }
}
