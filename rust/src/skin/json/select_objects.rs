//! 選曲スキンだけにあるオブジェクト

use super::builder::{Builder, cut};
use super::model::{Destination, SongList};
use crate::select::SkinBar;
use crate::skin::object::{SkinImage, SkinObject, SkinSource};

pub fn object(builder: &mut Builder, id: &str) -> Option<Box<dyn SkinObject>> {
    let model = builder.model;
    let songlist = model.songlist.as_ref().filter(|list| list.id == id)?;
    Some(Box::new(song_list(builder, songlist)))
}

/// 曲の並び。それぞれの場所は、バーの位置からの相対
fn song_list(builder: &mut Builder, list: &SongList) -> SkinBar {
    let mut bar = SkinBar::new();
    bar.center = usize::try_from(list.center).unwrap_or(0);
    let clickable = list.clickable.iter();
    let clickable = clickable.filter_map(|&index| usize::try_from(index).ok());
    bar.clickable = clickable.collect();
    // 選曲バー本体(選曲時/非選曲時)
    bar.unselected.resize_with(list.listoff.len(), || None);
    for (index, destination) in list.liston.iter().enumerate() {
        let (selected, unselected) = (bar_image(builder, destination), list.listoff.get(index));
        let unselected = unselected.and_then(|destination| {
            let mut image = bar_image(builder, &list.liston[index])?;
            builder.place(&mut image, destination);
            Some(image)
        });
        bar.selected.push(selected.map(|mut image| {
            builder.place(&mut image, destination);
            image
        }));
        if let Some(place) = bar.unselected.get_mut(index) {
            *place = unselected;
        }
    }
    let fill = |places: &mut [Option<SkinImage>], destinations: &[Destination]| {
        for (place, destination) in places.iter_mut().zip(destinations) {
            *place = builder.placed_image(destination);
        }
    };
    fill(&mut bar.lamps, &list.lamp);
    fill(&mut bar.player_lamps, &list.playerlamp);
    fill(&mut bar.rival_lamps, &list.rivallamp);
    fill(&mut bar.trophies, &list.trophy);
    fill(&mut bar.labels, &list.label);
    for (place, destination) in bar.texts.iter_mut().zip(&list.text) {
        let mut texts = builder.model.text.iter();
        let text = texts.find(|text| text.id == destination.id);
        let text = text.and_then(|text| builder.text(text));
        *place = text.map(|mut text| {
            builder.place(&mut text, destination);
            text
        });
    }
    for (place, destination) in bar.levels.iter_mut().zip(&list.level) {
        let number = builder.attached_number(&destination.id, None);
        *place = number.map(|(mut number, _)| {
            builder.place(&mut number, destination);
            number
        });
    }
    // 選曲バー分布グラフバー
    if let Some(destination) = &list.graph {
        let mut graphs = builder.model.graph.iter();
        let graph = graphs.rfind(|graph| graph.id == destination.id && graph.graph_type < 0);
        let graph = graph.and_then(|graph| builder.distribution_graph(graph));
        bar.graph = graph.map(|mut graph| {
            builder.place(&mut graph, destination);
            graph
        });
    }
    bar
}

/// バーの種類ごとの画像。動き方は最初の画像に合わせる
fn bar_image(builder: &Builder, destination: &Destination) -> Option<SkinImage> {
    let mut sets = builder.model.imageset.iter();
    let set = sets.find(|set| set.id == destination.id)?;
    let images = set.images.iter().map(|id| {
        let image = builder.image(id)?;
        let regions = builder.regions(&image.src, &cut!(image))?;
        Some((image, regions))
    });
    let images = images.collect::<Vec<_>>();
    let mut timers = images.iter().flatten();
    let timer = timers.find_map(|(image, _)| image.timer.clone());
    let mut cycles = images.iter().flatten();
    let cycle = cycles.find_map(|(image, _)| Some(image.cycle).filter(|&cycle| cycle != -1));
    let sources = images.into_iter().map(|image| {
        let (_, regions) = image?;
        Some(SkinSource::images(
            regions,
            timer.clone(),
            cycle.unwrap_or(-1),
        ))
    });
    Some(SkinImage::new(sources.collect(), None))
}
