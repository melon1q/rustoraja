use beatoraja::input::KeyEvent;
use beatoraja::input::keyboard::ControlKey;
use beatoraja::main_context::Request;
use beatoraja::main_state::StateMut;
use beatoraja::main_state::{Screen, SelectView};
use beatoraja::select::bar_manager::BarManager;
use beatoraja::select::{MusicSelectCommand, MusicSelector};
use beatoraja::skin::property::Event;
use beatoraja::{CourseData, CourseDataConstraint, MainStateType};

use crate::world::{World, wait};

fn selector(world: &mut World) -> MusicSelector {
    let mut bars = BarManager::new();
    bars.set_append_directory(
        "seven keys",
        beatoraja::select::bar::DirectoryBar::hash(
            "seven keys",
            world.main.database().songs_by("mode", "7"),
        )
        .into(),
    );
    let mut select = MusicSelector::new(&world.main, bars);
    world.enter(&mut select);
    select
}

fn press(world: &mut World, select: &mut MusicSelector, key: ControlKey) {
    world.main.input.set_control(key, true);
    world.frame(select, 20);
    world.main.input.set_control(key, false);
    world.frame(select, 400);
}

fn titles(select: &MusicSelector) -> Vec<String> {
    let bars = select.bars.bars().iter();
    bars.map(|bar| bar.title().to_string()).collect()
}

fn open_songs(world: &mut World) -> MusicSelector {
    let mut select = selector(world);
    let index = titles(&select)
        .iter()
        .position(|title| title == "seven keys")
        .unwrap();
    select.bars.set_selected_index(index);
    world.frame(&mut select, 20);
    press(world, &mut select, ControlKey::Enter);
    assert!(
        titles(&select).iter().all(|title| title.starts_with("one")),
        "{:?}",
        titles(&select)
    );
    select
}

#[test]
fn folders_are_opened_and_songs_are_played() {
    let mut world = World::new();
    let mut select = open_songs(&mut world);
    let count = select.bars.bars().len();
    assert_eq!(count, 2);
    let first = select.selected().unwrap().song().unwrap().song();
    press(&mut world, &mut select, ControlKey::Down);
    let second = select.selected().unwrap().song().unwrap().song();
    assert_ne!(first.sha256(), second.sha256());
    press(&mut world, &mut select, ControlKey::Up);
    let resource_song = world.main.resource.song.clone().unwrap();
    assert_eq!(resource_song.sha256(), first.sha256());

    press(&mut world, &mut select, ControlKey::Enter);
    assert_eq!(world.next_state(), Some(MainStateType::Decide));
    let model = world.main.resource.model.as_ref().unwrap();
    assert_eq!(model.sha256, first.sha256());

    press(&mut world, &mut select, ControlKey::Left);
    assert!(titles(&select).iter().any(|title| title == "seven keys"));
}

#[test]
fn panels_and_commands() {
    let mut world = World::new();
    let mut select = open_songs(&mut world);
    world.main.input.set_start(None, true);
    world.frame(&mut select, 20);
    assert_eq!(select.panel_state(), 1);
    let random = world.main.player.random;
    world.main.input.keys.change(KeyEvent {
        key: 0,
        pressed: true,
        time: 1,
    });
    world.frame(&mut select, 20);
    assert_ne!(world.main.player.random, random);
    world.main.input.keys.change(KeyEvent {
        key: 0,
        pressed: false,
        time: 2,
    });
    world.main.input.set_start(None, false);
    world.frame(&mut select, 20);
    assert_eq!(select.panel_state(), 0);

    // A panel opened by a click stays until it is closed.
    select.toggle_panel(&mut world.main, 2);
    world.frame(&mut select, 20);
    assert_eq!((select.panel_state(), select.click_panel()), (2, 2));
    press(&mut world, &mut select, ControlKey::Escape);
    assert_eq!((select.panel_state(), select.click_panel()), (0, 0));
    assert!(world.main.take_requests().is_empty());

    select.execute(&mut world.main, MusicSelectCommand::CopyMd5Hash);
    let requests = world.main.take_requests();
    let song = select.selected().unwrap().song().unwrap().song();
    assert!(matches!(&requests[..], [Request::CopyText { text, .. }] if *text == song.md5));

    // Folder of the song: both charts of "one".
    select.execute(&mut world.main, MusicSelectCommand::ShowSongsOnSameFolder);
    assert_eq!(select.bars.bars().len(), 2);

    press(&mut world, &mut select, ControlKey::Escape);
    assert!(matches!(world.main.take_requests()[..], [Request::Exit]));
}

#[test]
fn courses_apply_their_constraints() {
    let mut world = World::new();
    let songs = world.main.database().songs_by("mode", "7");
    let course = CourseData {
        name: "course".into(),
        songs: songs.into_iter().map(Some).collect(),
        constraint: vec![CourseDataConstraint::Class, CourseDataConstraint::Hcn],
        ..Default::default()
    };
    let bar: std::sync::Arc<beatoraja::select::bar::Bar> =
        beatoraja::select::bar::GradeBar::new(course).into();
    let mut select = selector(&mut world);
    select.bars.add_random_course(bar.clone());
    select.bars.set_bars(None, vec![bar], 0);
    world.main.player.random = 3;
    world.frame(&mut select, 20);
    assert!(select.has_constraint(CourseDataConstraint::Class));
    press(&mut world, &mut select, ControlKey::Enter);
    assert_eq!(world.next_state(), Some(MainStateType::Decide));
    assert_eq!((world.main.player.random, world.main.player.lnmode), (0, 2));
    let models = world.main.resource.course_models.as_ref().unwrap();
    assert_eq!(models.len(), 2);
    assert!(world.main.resource.course.is_some());
}

#[test]
fn the_note_graph_of_the_selected_song_is_loaded() {
    let mut world = World::new();
    let mut select = open_songs(&mut world);
    let song = select.selected().unwrap().song().unwrap().song();
    assert!(song.selection_graph.as_ref().is_none());
    wait("graph", || {
        world.frame(&mut select, 400);
        select
            .selected()
            .unwrap()
            .song()
            .unwrap()
            .song()
            .selection_graph
            .as_ref()
            .is_some()
    });
    press(&mut world, &mut select, ControlKey::Down);
    drop(song);
    press(&mut world, &mut select, ControlKey::Up);
    let event = Event::from_name("favorite_song").unwrap();
    let state = &mut StateMut {
        main: &mut world.main,
        screen: &mut select,
    };
    event.exec(state, 1, 0);
    select.shutdown(&mut world.main);
}
