use std::io;

use super::resource_check::{Missing, ResourceCheck, ResourceType};
use super::resource_resolver::{Lookup, resolve_bga, resolve_sound};
use crate::bms::model::{BmsModel, NoteId};

/// Checks whether the files a decoded chart refers to exist.
///
/// Only referenced definitions count: #WAV used by a note (including hidden,
/// layered and BG notes) and #BMP used by the BGA, layer or POOR layer. Charts
/// with #RANDOM count every definition, because the branch chosen while decoding
/// varies between decodes.
pub fn check(model: &BmsModel, lookup: &impl Lookup) -> io::Result<ResourceCheck> {
    let has_random = model.random().is_some_and(|random| !random.is_empty());
    let mut wav_events = vec![0; model.wav_list.len()];
    let mut bga_used = vec![false; model.bga_list.len()];
    for tl in &model.timelines {
        let lanes = 0..model.mode().key();
        let lane_notes = lanes
            .flat_map(|lane| [tl.note(lane), tl.hidden_note(lane)])
            .flatten();
        for note in lane_notes.chain(tl.background_notes().iter().copied()) {
            count_note(model, note, &mut wav_events);
        }
        let events = tl
            .event_layer
            .iter()
            .flat_map(|layer| layer.sequence.iter().flatten());
        let event_images = events.filter_map(|sequence| sequence.id);
        for id in [tl.bga, tl.layer].into_iter().chain(event_images) {
            if let Some(used) = usize::try_from(id).ok().and_then(|id| bga_used.get_mut(id)) {
                *used = true;
            }
        }
    }

    let mut result = ResourceCheck {
        sound_events: wav_events.iter().sum(),
        sound_missing_events: 0,
        bga_refs: 0,
        bga_missing: 0,
        missing: Vec::new(),
    };
    let mut add = |kind, id, name: &str, events| {
        if result.missing.len() < ResourceCheck::MAX_ENTRIES {
            result.missing.push(Missing {
                kind,
                id,
                name: name.into(),
                events,
                case_only: lookup.exists_ignoring_case(name),
            });
        }
    };
    for (id, (name, &events)) in model.wav_list.iter().zip(&wav_events).enumerate() {
        let is_referenced = !name.is_empty() && (has_random || events > 0);
        if is_referenced && resolve_sound(name, lookup)?.is_none() {
            result.sound_missing_events += events;
            add(ResourceType::Wav, id as i32, name, events);
        }
    }
    for (id, (name, &used)) in model.bga_list.iter().zip(&bga_used).enumerate() {
        if name.is_empty() || !(has_random || used) {
            continue;
        }
        result.bga_refs += 1;
        if resolve_bga(name, lookup)?.is_none() {
            result.bga_missing += 1;
            add(ResourceType::Bmp, id as i32, name, 0);
        }
    }
    let images = [
        (ResourceType::Stagefile, &model.stagefile),
        (ResourceType::Banner, &model.banner),
        (ResourceType::Backbmp, &model.backbmp),
    ];
    for (kind, name) in images {
        if !name.is_empty() && lookup.find(name)?.is_none() {
            add(kind, -1, name, 0);
        }
    }
    Ok(result)
}

fn count_note(model: &BmsModel, note: NoteId, wav_events: &mut [i32]) {
    let note = &model.notes[note];
    let layered = note.layered_notes.iter().map(|&note| &model.notes[note]);
    for note in std::iter::once(note).chain(layered) {
        if let Some(events) = usize::try_from(note.wav)
            .ok()
            .and_then(|wav| wav_events.get_mut(wav))
        {
            *events += 1;
        }
    }
}
