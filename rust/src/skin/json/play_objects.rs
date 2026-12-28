//! プレイスキンだけにあるオブジェクト

use super::builder::{Builder, cut, timer_id};
use super::model::{Destination, HiddenCover, Judge, NoteSet, PmChara};
use super::reader::DestinationOption;
use crate::graphics::Rectangle;
use crate::java_math::round_half_up;
use crate::main_context::PlaySkinState;
use crate::play::{
    LANE_LONG_IMAGES, LaneSource, SkinBga, SkinHidden, SkinJudge, SkinNote, SkinPractice,
};
use crate::skin::object::{Animation, SkinImage, SkinObject, SkinSource};
use crate::skin::pomyu_chara_loader::{Area, Chara, Part};
use crate::skin::skin_property::{OFFSET_HIDDEN_COVER, OFFSET_LIFT};

/// 場所のオフセットを加えることがあるので、`destination` を変える
pub fn object(builder: &mut Builder, destination: &mut Destination) -> Option<Box<dyn SkinObject>> {
    let model = builder.model;
    let id = destination.id.as_str();
    let mut object: Option<Box<dyn SkinObject>> = None;
    if let Some(note) = model.note.as_ref().filter(|note| note.id == id) {
        object = Some(Box::new(notes(builder, note)));
        if builder.notes_offset_center != 0 {
            destination.offsetcenter = builder.notes_offset_center;
        }
    }
    let id = destination.id.as_str();
    if let Some(cover) = model.hidden_cover.iter().find(|cover| cover.id == id) {
        let cover = hidden_cover(builder, cover)?;
        let offsets = [OFFSET_LIFT, OFFSET_HIDDEN_COVER];
        destination.offsets.extend(offsets);
        return Some(Box::new(cover));
    }
    if let Some(cover) = model.lift_cover.iter().find(|cover| cover.id == id) {
        let cover = HiddenCover {
            id: cover.id.clone(),
            src: cover.src.clone(),
            x: cover.x,
            y: cover.y,
            w: cover.w,
            h: cover.h,
            divx: cover.divx,
            divy: cover.divy,
            timer: cover.timer.clone(),
            cycle: cover.cycle,
            disappear_line: cover.disappear_line,
            is_linked_to_lift: cover.is_linked_to_lift,
        };
        if let Some(cover) = hidden_cover(builder, &cover) {
            destination.offsets.push(OFFSET_LIFT);
            return Some(Box::new(cover));
        }
    }
    if let Some(practice) = model.practice.as_ref().filter(|practice| practice.id == id) {
        play_state(builder).has_practice = true;
        let count = usize::try_from(practice.visible_items).unwrap_or(0);
        return Some(Box::new(SkinPractice::new(count)));
    }
    if model.bga.as_ref().is_some_and(|bga| bga.id == id) {
        let expand = builder.state.main.config.bga_expand;
        return Some(Box::new(SkinBga::new(expand)));
    }
    if let Some(judge) = model.judge.iter().find(|judge| judge.id == id) {
        return Some(Box::new(self::judge(builder, judge)));
    }
    let mut charas = model.pmchara.iter().filter(|chara| chara.id == id);
    let chara = charas
        .find(|chara| !destination.dst.is_empty() && builder.source_path(&chara.src).is_some());
    if let Some(chara) = chara {
        return pomyu_chara(builder, chara, destination).map(|image| Box::new(image) as _);
    }
    object
}

fn play_state<'a>(builder: &'a mut Builder) -> &'a mut PlaySkinState {
    let state = &mut builder.skin.state;
    state.play.get_or_insert_with(PlaySkinState::default)
}

fn hidden_cover(builder: &Builder, cover: &HiddenCover) -> Option<SkinHidden> {
    let regions = builder.regions(&cover.src, &cut!(cover))?;
    let images = Animation::new(regions, cover.timer.clone(), cover.cycle);
    let mut object = SkinHidden::new(images);
    object.set_disappear_line(cover.disappear_line as f32 * builder.skin.scale.1);
    object.is_linked_to_lift = cover.is_linked_to_lift;
    Some(object)
}

/// 色も含めて、続きの画像を使うものがあれば `active` の側の名前で書かれている
fn long_note_images(note: &NoteSet) -> [&[String]; LANE_LONG_IMAGES] {
    let (body, active) = if note.lnbody_active.is_empty() {
        (&note.lnbody, &note.lnactive)
    } else {
        (&note.lnbody_active, &note.lnbody)
    };
    let hell = if note.hcnbody_active.is_empty() {
        [
            &note.hcnbody,
            &note.hcnactive,
            &note.hcndamage,
            &note.hcnreactive,
        ]
    } else {
        [
            &note.hcnbody_active,
            &note.hcnbody,
            &note.hcnbody_reactive,
            &note.hcnbody_miss,
        ]
    };
    [
        &note.lnend,
        &note.lnstart,
        body,
        active,
        &note.hcnend,
        &note.hcnstart,
        hell[0],
        hell[1],
        hell[2],
        hell[3],
    ]
}

fn source_height(source: Option<&SkinSource>) -> i32 {
    let Some(SkinSource::Images(images)) = source else {
        return 0;
    };
    let first = images.frames.first().and_then(Option::as_ref);
    first.map_or(0, |region| region.height)
}

fn notes(builder: &mut Builder, note: &NoteSet) -> SkinNote {
    let model = builder.model;
    let expansion = &note.expansionrate;
    let state = play_state(builder);
    state.close = model.close.into();
    state.load_end = model.loadend.into();
    state.play_start = model.playstart.into();
    state.bomb_judge = usize::try_from(model.judgetimer).unwrap_or(0);
    state.finish_margin = model.finishmargin.into();
    if let [width, height, ..] = expansion[..] {
        state.note_expansion_rate = [width, height];
    }

    let mut notes = builder.image_sources(&note.note).into_iter();
    let mut mines = builder.image_sources(&note.mine).into_iter();
    let mut long = long_note_images(note).map(|ids| builder.image_sources(ids).into_iter());
    let (dx, dy) = builder.ratio();
    let area = |x: Option<i32>, y: Option<i32>, w: Option<i32>, h: Option<i32>| {
        let value = |value: Option<i32>, rate: f32| value.unwrap_or(0) as f32 * rate;
        Rectangle::new(value(x, dx), value(y, dy), value(w, dx), value(h, dy))
    };
    let missed_note_y = note
        .dst2
        .map(|y| round_half_up((y as f32 * dy).into()) as i32);
    let mut lanes = Vec::new();
    for (index, frame) in note.dst.iter().take(note.note.len()).enumerate() {
        let source = notes.next().flatten();
        let scale = match note.size.get(index) {
            Some(size) => *size * dy,
            None => source_height(source.as_ref()) as f32 * dy,
        };
        lanes.push(LaneSource {
            region: area(frame.x, frame.y, frame.w, frame.h),
            scale,
            missed_note_y,
            note: source,
            long: std::array::from_fn(|kind| long[kind].next().flatten()),
            mine: mines.next().flatten(),
        });
    }
    let mut object = SkinNote::new(lanes, builder.skin.width);
    let groups = note.group.iter().map(|group| {
        let frame = group.dst.first().cloned().unwrap_or_default();
        area(frame.x, frame.y, frame.w, frame.h)
    });
    object.groups = groups.collect();
    let count = note.group.len();
    let lines = |lines: &[Destination]| {
        let mut images = builder.placed_images(&lines[..lines.len().min(count)]);
        images.resize_with(count, || None);
        images
    };
    object.lines.section = lines(&note.group);
    object.lines.bpm = lines(&note.bpm);
    object.lines.stop = lines(&note.stop);
    object.lines.time = lines(&note.time);
    object
}

fn judge(builder: &mut Builder, judge: &Judge) -> SkinJudge {
    let index = usize::try_from(judge.index).unwrap_or(0);
    let mut object = SkinJudge::new(index, judge.shift);
    for (index, destination) in judge.images.iter().enumerate() {
        if let Some(image) = builder.placed_image(destination) {
            object.set_image(index, image);
        }
        let Some(destination) = judge.numbers.get(index) else {
            continue;
        };
        let Some((mut number, digits)) = builder.attached_number(&destination.id, Some(2)) else {
            continue;
        };
        number.placement_mut().is_relative = true;
        // 位置は中央を指す
        let mut destination = destination.clone();
        for frame in &mut destination.dst {
            if let (Some(x), Some(w)) = (&mut frame.x, frame.w) {
                *x = x.wrapping_sub(w.wrapping_mul(digits) / 2);
            }
        }
        builder.place(&mut number, &destination);
        object.set_count(index, number);
    }
    let regions = &mut play_state(builder).judge_regions;
    *regions = (*regions).max(index + 1);
    object
}

fn pomyu_chara(
    builder: &mut Builder,
    chara: &PmChara,
    destination: &Destination,
) -> Option<SkinImage> {
    let path = builder.source_path(&chara.src)?.to_path_buf();
    let part = Part::from_id(chara.chara_type?)?;
    let frame = destination.dst.first()?;
    let value = |value: Option<i32>| value.unwrap_or(0) as f32;
    let area = Area {
        x: value(frame.x),
        y: value(frame.y),
        width: value(frame.w),
        height: value(frame.h),
    };
    let options = destination.op.iter().filter_map(|option| match option {
        DestinationOption::Id(id) if *id != 0 => Some(*id),
        _ => None,
    });
    let mut options = options.chain([0; 3]);
    let options = std::array::from_fn(|_| options.next().unwrap_or(0));
    let chara = Chara {
        path: &path,
        part,
        is_second_color: chara.color == 2,
        is_second_side: chara.side == 2,
        area,
        timer: timer_id(destination.timer.as_ref()),
        options,
        offset: destination.offset,
    };
    chara.load(&mut builder.skin)
}
