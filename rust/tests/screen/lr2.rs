use std::fs;
use std::path::Path;

use beatoraja::Resolution;
use beatoraja::graphics::Rectangle;
use beatoraja::main_state::StateRef;
use beatoraja::play::{SkinGauge, SkinJudge, SkinNote};
use beatoraja::result::MusicResult;
use beatoraja::select::SkinBar;
use beatoraja::skin::SkinType;
use beatoraja::skin::graph::{
    SkinBpmGraph, SkinGaugeGraph, SkinNoteDistributionGraph, SkinTimingDistributionGraph,
};
use beatoraja::skin::lr2;
use beatoraja::skin::object::{ClickType, SkinImage, SkinNumber, SkinObject, SkinSlider};
use beatoraja::skin::skin_config::Property;
use beatoraja::skin::text::{SkinText, TextFont};

use crate::world::World;

fn destination(command: &str, index: i32, time: i32, area: [i32; 4]) -> String {
    let [x, y, w, h] = area;
    format!("#{command},{index},{time},{x},{y},{w},{h},0,255,255,255,255,0,0,0,0,0,0,0,0,0,\n")
}

fn image(root: &Path) {
    image::RgbaImage::from_pixel(120, 24, image::Rgba([255, 255, 255, 255]))
        .save(root.join("parts.png"))
        .unwrap();
}

#[test]
fn loads_csv_includes_and_common_objects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.lr2skin");
    image(dir.path());
    fs::write(
        dir.path().join("font.lr2font"),
        "#S,12\n#M,1\n#T,0,parts.png\n#R,65,0,0,0,12,12\n",
    )
    .unwrap();
    let mut included = "#SRC_IMAGE,0,1,0,0,120,24,10,2,0,0\n".to_owned();
    included += &destination("DST_IMAGE", 0, 0, [10, 20, 30, 40]);
    included += &destination("DST_IMAGE", 0, 100, [20, 30, -30, -40]);
    included += "#SRC_NUMBER,0,1,0,0,120,12,10,1,0,0,10,1,3,0,0\n";
    included += &destination("DST_NUMBER", 0, 0, [50, 60, 12, 12]);
    included += "#SRC_BUTTON,0,1,0,0,120,12,2,1,0,0,11,1,-1,0,0\n";
    included += &destination("DST_BUTTON", 0, 0, [0, 0, 10, 10]);
    included += "#SRC_SLIDER,0,1,0,0,12,12,1,1,0,0,1,60,1,0\n";
    included += &destination("DST_SLIDER", 0, 0, [0, 0, 10, 10]);
    included += "#SRC_TEXT,0,0,10,1,0,0\n";
    included += &destination("DST_TEXT", 0, 0, [0, 20, 100, 12]);
    // A recursive include must not hang or prevent the remaining objects loading.
    included += "#INCLUDE,LR2files\\Theme\\parts.csv\n";
    fs::write(dir.path().join("parts.csv"), included).unwrap();
    fs::write(&path, "#INFORMATION,6,Test,Author\n#RESOLUTION,0\n#CUSTOMOPTION,Parts,900,On,Off\n#IMAGE,LR2files\\Theme\\missing.png\n#IMAGE,LR2files\\Theme\\parts.png\n#LR2FONT,LR2files\\Theme\\font.lr2font\n#IF,900\n#INCLUDE,LR2files\\Theme\\parts.csv\n#ENDIF\n#STARTINPUT,50\n#FADEOUT,200\n").unwrap();
    let mut world = World::new();
    world.main.config.skinpath = dir.path().to_string_lossy().into_owned();
    world.main.config.resolution = Resolution::Hd;
    let screen = MusicResult::new();
    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };
    let mut skin =
        beatoraja::skin::load(&path, SkinType::Decide, &Property::default(), state).unwrap();
    assert_eq!(skin.objects().len(), 5);
    assert_eq!(skin.state.input, 50);
    assert_eq!(skin.state.fadeout, 200);
    assert_eq!(skin.options.get(&900), Some(&true));
    let mut images = skin.objects_of::<SkinImage>();
    let image = images.next().unwrap();
    let timer = image.placement().timer.as_ref();
    assert!(
        timer.is_none(),
        "0 means no timer, not a timer that never starts"
    );
    assert_eq!(
        image.placement().destinations()[0].region,
        Rectangle::new(20.0, 630.0, 60.0, 60.0)
    );
    assert_eq!(
        image.placement().destinations()[1].region,
        Rectangle::new(-20.0, 675.0, 60.0, 60.0)
    );
    let frame = image.image(0, 0, state).unwrap();
    assert_eq!((frame.width, frame.height), (12, 12));
    assert_eq!(
        images
            .next()
            .unwrap()
            .placement()
            .click
            .as_ref()
            .unwrap()
            .kind,
        Some(ClickType::Horizontal)
    );
    drop(images);
    assert_eq!(skin.objects_of::<SkinNumber>().next().unwrap().digits, 3);
    assert_eq!(skin.objects_of::<SkinSlider>().next().unwrap().range, 120);
    let text = skin.objects_of::<SkinText>().next().unwrap();
    assert!(matches!(text.font(), TextFont::Image(_)));
}

#[test]
fn builds_play_notes_and_select_bars() {
    let dir = tempfile::tempdir().unwrap();
    image(dir.path());
    let mut world = World::new();
    world.main.config.skinpath = dir.path().to_string_lossy().into_owned();
    world.main.config.resolution = Resolution::Sd;
    let screen = MusicResult::new();
    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };

    let path = dir.path().join("play.lr2skin");
    let mut csv = "#INFORMATION,0,Play,Test\n#IMAGE,LR2files\\Theme\\parts.png\n#SRC_NOTE,1,0,0,0,12,12,1,1,0,0\n#SRC_LN_BODY,1,0,12,0,12,12,1,1,0,0\n".to_owned();
    csv += &destination("DST_NOTE", 1, 0, [20, 440, 12, 10]);
    csv += "#SRC_NOTE,0,0,24,0,12,12,1,1,0,0\n";
    csv += &destination("DST_NOTE", 0, 0, [0, 440, 12, 10]);
    csv += "#SRC_LINE,0,0,0,0,12,12,1,1,0,0\n";
    csv += &destination("DST_LINE", 0, 0, [0, 449, 100, 1]);
    csv += "#SRC_NOWJUDGE_1P,5,0,0,0,12,12,1,1,0,0,0\n";
    csv += &destination("DST_NOWJUDGE_1P", 5, 0, [30, 400, 12, 12]);
    csv += "#SRC_GROOVEGAUGE,0,0,0,0,120,12,4,1,0,0,0,0,50,0,3,33,0,500\n";
    csv += &destination("DST_GROOVEGAUGE", 0, 0, [0, 460, 100, 10]);
    fs::write(&path, csv).unwrap();
    let mut skin = lr2::load(&path, SkinType::Play7Keys, &Property::default(), state).unwrap();
    let note = skin.objects_of::<SkinNote>().next().unwrap();
    assert_eq!(note.lanes().len(), 8);
    assert_eq!(
        note.lanes()[0].region,
        Rectangle::new(20.0, 30.0, 12.0, 450.0)
    );
    assert_eq!(note.lanes()[7].region.x, 0.0);
    assert!(note.lines.section[0].is_some());
    assert!(note.sources[0].long[6].image(0, state).is_some());
    assert!(
        skin.objects_of::<SkinJudge>()
            .next()
            .unwrap()
            .image(0)
            .is_some()
    );
    assert!(skin.objects_of::<SkinGauge>().next().is_some());

    let path = dir.path().join("select.lr2skin");
    let mut csv = "#INFORMATION,5,Select,Test\n#IMAGE,LR2files\\Theme\\parts.png\n#SRC_BAR_BODY,0,0,0,0,120,24,1,1,0,0\n#BAR_CENTER,1\n#BAR_AVAILABLE,0,2\n".to_owned();
    csv += &destination("DST_BAR_BODY_OFF", 0, 0, [0, 0, 120, 24]);
    csv += &destination("DST_BAR_BODY_ON", 1, 0, [0, 24, 120, 24]);
    csv += "#SRC_BAR_LAMP,2,0,0,0,12,12,1,1,0,0\n";
    csv += &destination("DST_BAR_LAMP", 2, 0, [10, 2, 12, 12]);
    fs::write(&path, csv).unwrap();
    let mut skin = lr2::load(&path, SkinType::MusicSelect, &Property::default(), state).unwrap();
    let bar = skin.objects_of::<SkinBar>().next().unwrap();
    assert_eq!(bar.center, 1);
    assert_eq!(bar.clickable, [0, 1, 2]);
    assert!(bar.unselected[0].is_some() && bar.selected[1].is_some());
    assert_eq!(
        bar.lamps[4].as_ref().unwrap().placement().destinations()[0].region,
        Rectangle::new(10.0, -14.0, 12.0, 12.0)
    );
    assert!(bar.lamps[2].is_some() && bar.lamps[3].is_some());
}

#[test]
fn a_chara_without_a_timer_is_always_shown() {
    let dir = tempfile::tempdir().unwrap();
    image(dir.path());
    let chara = "#CharBMP\tparts.png\n#Size\t12\t12\n#01\t0\t0\t12\t12\n#02\t0\t0\t12\t12\n#Patern\t1\t0101\t0202\n";
    fs::write(dir.path().join("a.chp"), chara).unwrap();
    let mut world = World::new();
    world.main.config.skinpath = dir.path().to_string_lossy().into_owned();
    world.main.config.resolution = Resolution::Sd;
    let screen = MusicResult::new();
    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };
    let path = dir.path().join("play.lr2skin");
    let has_timer = |timer: i32| {
        let csv = format!(
            "#INFORMATION,0,Play,Test\n#DST_PM_CHARA_ANIMATION,0,0,12,12,1,0,{timer},0,0,0,0,LR2files\\Theme\\a.chp\n"
        );
        fs::write(&path, csv).unwrap();
        let mut skin = lr2::load(&path, SkinType::Play9Keys, &Property::default(), state).unwrap();
        let chara = skin.objects_of::<SkinImage>().next().unwrap();
        chara.placement().timer.is_some()
    };
    assert!(has_timer(40));
    assert!(!has_timer(0));
}

#[test]
fn separately_defined_lamps_and_titles_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    image(dir.path());
    fs::write(
        dir.path().join("font.lr2font"),
        "#S,12\n#M,1\n#T,0,parts.png\n#R,65,0,0,0,12,12\n",
    )
    .unwrap();
    let mut world = World::new();
    world.main.config.skinpath = dir.path().to_string_lossy().into_owned();
    world.main.config.resolution = Resolution::Sd;
    let screen = MusicResult::new();
    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };
    let path = dir.path().join("select.lr2skin");
    // The assist lamp (9 -> 2) comes before the easy lamp (2 -> 4, 2, 3).
    let mut csv = "#INFORMATION,5,Select,Test\n#IMAGE,LR2files\\Theme\\parts.png\n#LR2FONT,LR2files\\Theme\\font.lr2font\n#SRC_BAR_BODY,0,0,0,0,120,24,1,1,0,0\n#BAR_CENTER,0\n#SRC_BAR_LAMP,9,0,0,0,24,24,1,1,0,0\n#SRC_BAR_LAMP,2,0,0,0,12,12,1,1,0,0\n#SRC_BAR_LAMP,2,0,0,0,12,12,0,0,0,0\n".to_owned();
    csv += &destination("DST_BAR_BODY_OFF", 0, 0, [0, 0, 120, 24]);
    csv += &destination("DST_BAR_LAMP", 2, 0, [10, 2, 12, 12]);
    csv += "#SRC_BAR_TITLE,0,0,10,1,1,0\n";
    csv += &destination("DST_BAR_TITLE", 0, 0, [0, 0, 100, 12]);
    fs::write(&path, csv).unwrap();
    let mut skin = lr2::load(&path, SkinType::MusicSelect, &Property::default(), state).unwrap();
    let bar = skin.objects_of::<SkinBar>().next().unwrap();
    let mut width = |lamp: usize| {
        let lamp = bar.lamps[lamp].as_mut().unwrap();
        lamp.image(0, 0, state).unwrap().width
    };
    assert_eq!([2, 3, 4].map(&mut width), [24, 12, 12]);
    let title = bar.texts[0].as_ref().unwrap();
    assert!(!title.is_editable && title.writer.is_none());
}

#[test]
fn result_charts_use_source_dimensions_and_result_timing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.lr2skin");
    let mut csv = "#INFORMATION,7,Result,Test\n#STARTINPUT,100,250\n#SRC_GAUGECHART_1P,0,0,0,0,0,2,0,0,0,0,100,40,0,500\n".to_owned();
    csv += &destination("DST_GAUGECHART_1P", 0, 0, [20, 300, 0, 0]);
    csv += "#SRC_GAUGECHART_2P,0,0,0,0,0,2,0,0,0,0,90,35,0,500\n";
    csv += &destination("DST_GAUGECHART_2P", 0, 0, [25, 325, 0, 0]);
    csv += "#SRC_NOTECHART_1P,0,0,0,0,0,0,0,0,0,0,100,45,0,0,100,0,0,0,0\n";
    csv += &destination("DST_NOTECHART_1P", 0, 0, [10, 350, 0, 0]);
    csv += "#SRC_BPMCHART,120,40,100,2,ffffff,ffffff,ffffff,ffffff,ffffff,ffffff\n";
    csv += &destination("DST_BPMCHART", 0, 0, [10, 400, 0, 0]);
    csv += "#SRC_TIMINGCHART_1P,0,0,0,100,30,1,ffffff,ffffff,ffffff,ffffff,ffffff,ffffff,ffffff,ffffff,1,1\n";
    csv += &destination("DST_TIMINGCHART_1P", 0, 0, [10, 450, 0, 0]);
    fs::write(&path, csv).unwrap();
    let mut world = World::new();
    world.main.config.resolution = Resolution::Sd;
    let screen = MusicResult::new();
    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };
    let mut skin = lr2::load(&path, SkinType::Result, &Property::default(), state).unwrap();
    assert_eq!(skin.state.input, 100);
    assert_eq!(skin.state.rank_time, 250);
    let gauges: Vec<_> = skin.objects_of::<SkinGaugeGraph>().collect();
    assert_eq!(gauges.len(), 2);
    assert_eq!(
        gauges[0].placement().destinations()[0].region,
        Rectangle::new(20.0, 180.0, 100.0, 40.0)
    );
    assert_eq!(gauges[1].player, 1);
    drop(gauges);
    assert_eq!(
        skin.objects_of::<SkinNoteDistributionGraph>()
            .next()
            .unwrap()
            .placement()
            .destinations()[0]
            .region
            .width,
        100.0
    );
    assert!(skin.objects_of::<SkinBpmGraph>().next().is_some());
    assert!(
        skin.objects_of::<SkinTimingDistributionGraph>()
            .next()
            .is_some()
    );
}
