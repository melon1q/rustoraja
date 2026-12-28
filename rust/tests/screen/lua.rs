//! The functions that a Lua skin sees.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use beatoraja::BmsPlayerMode;
use beatoraja::input::KeyEvent;
use beatoraja::main_state::{Screen, StateMut, StateRef};
use beatoraja::play::BmsPlayer;
use beatoraja::preview::{PreviewSandbox, preview_guard};
use beatoraja::result::MusicResult;
use beatoraja::skin::lua::SkinLua;
use beatoraja::skin::property::TimerProperty;
use beatoraja::skin::skin_property::TIMER_PLAY;
use beatoraja::skin::{Skin, SkinHeader};

use crate::play::{enter, select};
use crate::world::World;

/// Runs a script file with the state.
fn run(lua: &SkinLua, world: &World, screen: &dyn Screen, script: &str) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("test.lua");
    fs::write(&path, script).unwrap();
    let state = StateRef {
        main: &world.main,
        screen,
    };
    if let Err(error) = lua.run_file(Some(state), &path) {
        panic!("{error}");
    }
}

fn skin(is_global: bool, directory: &Path) -> SkinLua {
    let lua = SkinLua::new(is_global).unwrap();
    lua.set_directory(directory).unwrap();
    lua.export_state().unwrap();
    lua
}

#[test]
fn libraries_and_limits() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("part.lua"), "return {name = ...}").unwrap();
    let world = World::new();
    let screen = MusicResult::new();
    let lua = SkinLua::new(false).unwrap();
    lua.set_directory(root.path()).unwrap();
    run(
        &lua,
        &world,
        &screen,
        r#"
        assert(_VERSION == 'Luaj-jse 3.0.2')
        assert(tostring(1 / 3) == '0.33333334')
        assert(require('part').name == 'part')
        assert(next(require('main_state')) == nil)
        local environment = setmetatable({}, {__index = function() return 37 end})
        assert(assert(load('return value', 'name', 't', environment))() == 37)
        local java = require('luajava')
        for _, name in ipairs({'java.lang.System', 'java.lang.Runtime', 'java.lang.ProcessBuilder'}) do
            assert(not pcall(java.bindClass, name))
        end
        assert(java.createProxy == nil and package.loadlib == nil)
        assert(os.execute == nil and debug.sethook == nil and os.time() > 0)
        assert(not pcall(require, 'org.luaj.vm2.lib.jse.LuajavaLib'))
        "#,
    );

    let sandbox = SkinLua::sandboxed(false).unwrap();
    sandbox.set_directory(root.path()).unwrap();
    let path = root.path().join("sandbox.lua");
    let script = r#"
        assert(luajava == nil and os == nil and debug == nil and package.loadlib == nil)
        assert(not pcall(require, 'luajava'))
        assert(require('part').name == 'part')
        assert(loadfile('/etc/passwd') == nil and io.open('/etc/passwd') == nil)
        assert(io.open('made.txt', 'w'):write('x'))
        return {1, 2}
    "#;
    fs::write(&path, script).unwrap();
    let result = sandbox.run_file(None, &path).unwrap();
    assert_eq!(result.as_table().unwrap().raw_len(), 2);
    assert!(!root.path().join("made.txt").exists());
    assert!(sandbox.run_file(None, Path::new("/etc/passwd")).is_err());
}

#[test]
fn files_and_devices() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(root.path().join("file.txt"), "a\r\nb").unwrap();
    fs::write(outside.path().join("keep.txt"), "keep").unwrap();
    fs::create_dir(root.path().join("directory")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
    let mut world = World::new();
    let screen = MusicResult::new();
    let lua = skin(true, root.path());
    world.main.devices.buttons[0] = true;
    world.main.devices.just_pressed_keys.insert(19);
    world.main.devices.cursor = (123, 456);
    world.main.devices.cursor_delta = (-3, 4);
    world.main.devices.screen = (1000, 1000);
    world.main.skin.source_size = (2000.0, 500.0);
    run(
        &lua,
        &world,
        &screen,
        r#"
        local j = require('luajava')
        local f = j.newInstance('java.io.File', 'file.txt')
        assert(f:isFile() and not f:isDirectory() and f:getName() == 'file.txt')
        assert(tostring(f) == f:getPath())
        local d = j.new(j.bindClass('java.io.File'), '.')
        assert(d:isDirectory() and d:mkdir() == false)
        local found = false
        for _, v in ipairs(d:listFiles()) do found = found or v:getName() == 'file.txt' and v:isFile() end
        assert(found)
        assert(not file_delete('directory') and not file_delete('link/keep.txt') and not file_delete('../keep.txt'))
        assert(file_count_lines('file.txt') == 2 and file_read_lines('file.txt')[2] == 'b')
        assert(file_write('new/a.txt', 'x\n') and file_append('new/a.txt', 'y\n'))
        assert(file_count_lines('new/a.txt') == 2)
        local names, count = file_list('new', '[^/]+%.txt')
        assert(names == 'a.txt\n' and count == 1)
        assert(file_exists('new/a.txt') and file_delete('new/a.txt') and not file_exists('new/a.txt'))
        assert(not pcall(file_exists, '../keep.txt'))
        local out = io.open('io.txt', 'w'); out:write('1 2\n', 3); out:close()
        for line in io.lines('io.txt') do found = line end
        assert(found == '3')

        local g = j.bindClass('com.badlogic.gdx.Gdx')
        local i = j.bindClass('com.badlogic.gdx.Input')
        assert(g.input:isButtonPressed(i.Buttons.LEFT) and g.input:isKeyJustPressed(i.Keys.UP))
        assert(g.input.getX() == 123 and g.input:getY() == 456 and g.input:getDeltaX() == -3)
        assert(not g.input:isButtonPressed(999) and not g.input:isKeyJustPressed(-1))
        assert(key_just_pressed('up') and not key_pressed('up') and mouse_pressed(0))
        assert(mouse_x() == 246 and mouse_y() == 272)
        assert(not open_url('https://example.com'))
        "#,
    );
    assert!(outside.path().join("keep.txt").exists());

    let sandbox = SkinLua::sandboxed(true).unwrap();
    sandbox.set_directory(root.path()).unwrap();
    sandbox.export_state().unwrap();
    let path = root.path().join("sandbox.lua");
    let script = "assert(not file_delete('file.txt') and not open_url('https://example.com')); assert(http_get_async('https://example.com') == nil)";
    fs::write(&path, script).unwrap();
    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };
    sandbox.run_file(Some(state), &path).unwrap();
}

#[test]
fn state_and_timers() {
    let root = tempfile::tempdir().unwrap();
    let mut world = World::new();
    let mut screen = MusicResult::new();
    let lua = skin(false, root.path());
    world.frame(&mut screen, 5);
    run(
        &lua,
        &world,
        &screen,
        r#"
        local s, t, e = require('main_state'), require('timer_util'), require('event_util')
        assert(s.option(-9999999) == false and s.option('no such option') == false)
        assert(s.time() == 5000 and s.timer(10000) == s.timer_off_value)
        assert(s.timer_is_off(10000) and s.timer_elapsed(10000) == -1)
        assert(s.set_timer(10000, 2000) and s.timer(10000) == 2000)
        assert(s.timer_elapsed_ms(10000) == 3 and t.timer_function(10000)() == 2000)
        assert(t.now_timer(2000) == 3000 and t.is_timer_off(s.timer_off_value))
        assert(not pcall(s.set_timer, 1, 0))
        assert(s.clear_best() == nil and s.exscore() == 0)
        assert(s.set_volume_sys(0.25) and s.volume_sys() ~= 0.25)
        assert(s.set_effect_type(0, 99) == false and s.effect_type(7) == nil)
        assert(s.equalizer_bands() == 7 and s.set_equalizer_gain(1, 3))
        local a, b = s.numbers(20, 21)
        assert(type(a) == 'number' and type(b) == 'number' and a == s.number(20))
        assert(s.key_log_count(0, 1, 'press')() == 0 and s.key_log_timer(0, 1, 1)() == s.timer_off_value)
        local density = s.key_log_density({kind = 'smooth'})
        assert(s.key_log_float(density)() == 0)

        local on, count = true, 0
        local timer = t.timer_observe_boolean(function() count = count + 1; return on end)
        assert(timer() == 5000 and count == 1)
        on = false
        assert(timer() == s.timer_off_value)
        local passive = t.new_passive_timer()
        passive.turn_on()
        assert(passive.timer() == 5000)
        passive.turn_off()
        assert(passive.timer() == s.timer_off_value)
        local event = e.event_min_interval(10, function() count = count + 10 end)
        event(); event()
        assert(count == 12)
        "#,
    );
    // The settings change after the pass.
    let mut state = StateMut {
        main: &mut world.main,
        screen: &mut screen,
    };
    Skin::new(SkinHeader::default()).update_custom_objects(&mut state);
    assert_eq!(world.main.config.audio.systemvolume, 0.25);
    assert_eq!(world.main.config.audio.equalizer_gain(1), 3.0);

    let state = StateRef {
        main: &world.main,
        screen: &screen,
    };
    assert!(lua.boolean_script("1 == 1").unwrap().get(state));
    assert_eq!(lua.integer_script("7.9").unwrap()(state), Some(7));
    assert_eq!(lua.integer_script("-2147483648").unwrap()(state), None);
    assert_eq!(lua.string_script("1.5").unwrap()(state), "1.5");
    assert!(lua.boolean_script("1 =").is_none());
    assert_eq!(lua.integer_script("error('x')").unwrap()(state), Some(0));
    let script = "(function() local n = 0; return function() n = n + 1; return n end end)()";
    let timer = lua.timer_script(script, Some(state)).unwrap();
    let TimerProperty::Function(function) = timer else {
        panic!("expected a function");
    };
    assert_eq!((function(state), function(state)), (Some(1), Some(2)));
}

#[test]
fn key_log_in_play() {
    let root = tempfile::tempdir().unwrap();
    let mut world = World::new();
    let mut player = BmsPlayer::new();
    select(&mut world, "one", BmsPlayerMode::PLAY);
    enter(&mut world, &mut player);
    let lua = skin(true, root.path());
    run(
        &lua,
        &world,
        &player,
        r#"
        presses = key_log_count(0, 1, 'press')
        rate = key_log_rate({offset = 1, kinds = {'pg', 'gr'}})
        judge, timer1 = key_log_judge(0, 1, 1), key_log_timer(0, 1, 1)
        total = key_log_total(0, 1)
        density = key_log_density({kind = 'instant'})
        trend = key_log_trend({density = density, samples = 4})
        assert(key_log_trend_size(trend) == 4)
        value, peak = key_log_float(density), key_log_int(key_log_density_peak(density))
        assert(not pcall(key_log_count, 0, 1, 'unknown'))
        assert(presses() == 0 and judge() == 0)
        "#,
    );
    while !world.main.timer.is_on(TIMER_PLAY) {
        world.frame(&mut player, 10);
    }
    // The first note is at 2000 ms.
    let start = world.main.timer.get(TIMER_PLAY).unwrap();
    for (time, pressed) in [(2_000_000, true), (2_050_000, false)] {
        world.main.input.keys.change(KeyEvent {
            key: 0,
            pressed,
            time,
        });
    }
    while world.main.timer.now_micro_time() - start < 2_100_000 {
        world.frame(&mut player, 10);
    }
    let script = format!(
        "assert(presses() == 1 and rate() == 1 and judge() == 1, judge())
         assert(timer1() == {start} + 2000000, timer1())
         assert(total() == 1 and value() > 0.8 and value() < 1 and peak() == 1, total() .. '|' .. value() .. '|' .. peak())"
    );
    run(&lua, &world, &player, &script);
}

/// What a skin writes while it is previewed stays in memory.
#[test]
fn preview_keeps_files_in_memory() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("skin");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("real.txt"), "real").unwrap();
    let world = World::new();
    let screen = MusicResult::new();
    let lua = skin(false, &root);
    let preview = |script: &str| {
        let sandbox = Arc::new(PreviewSandbox::default());
        preview_guard::call(sandbox.clone(), || run(&lua, &world, &screen, script));
        sandbox
    };
    let sandbox = preview(
        r#"
        local function read(name)
            local file = assert(io.open(name, 'r'))
            local text = file:read('*a'); file:close()
            return text
        end
        local function write(name, mode, text)
            local file = assert(io.open(name, mode)); file:write(text); file:close()
        end
        assert(read('real.txt') == 'real')
        write('nested/new.txt', 'w', 'new')
        write('nested/new.txt', 'a', '!')
        assert(read('nested/new.txt') == 'new!')
        write('real.txt', 'a', '+')
        assert(read('real.txt') == 'real+')
        write('real.txt', 'r+', 'R')
        assert(read('real.txt') == 'Real+')
        local temp = assert(io.tmpfile()); temp:write('temp'); temp:close()
        "#,
    );
    let names = fs::read_dir(&root).unwrap().map(|entry| entry.unwrap());
    assert_eq!(
        names.map(|entry| entry.file_name()).collect::<Vec<_>>(),
        ["real.txt"]
    );
    assert_eq!(fs::read_to_string(root.join("real.txt")).unwrap(), "real");
    let kept = sandbox.read_file(&root.join("nested/new.txt"));
    assert_eq!(kept.as_deref(), Some(b"new!".as_slice()));
    assert_eq!(sandbox.file_count(), 2);

    let script = "assert(io.open('nested/new.txt', 'r') == nil)";
    run(&lua, &world, &screen, script);
    preview(script);
    preview("assert(io.open('../outside.txt', 'w') == nil)");
    assert!(!parent.path().join("outside.txt").exists());
}

#[test]
fn preview_blocks_state_writes() {
    let root = tempfile::tempdir().unwrap();
    let world = World::new();
    let screen = MusicResult::new();
    let lua = skin(true, root.path());
    let sandbox = Arc::new(PreviewSandbox::default());
    let script = "assert(set_volume_sys(0.123) == false and set_equalizer_enabled(true) == false)
        assert(set_effect_param(0, 0, 10) == false and event_exec(15) == false)";
    let config = world.main.config.clone();
    preview_guard::call(sandbox.clone(), || run(&lua, &world, &screen, script));
    assert!(world.main.config == config);
    assert_eq!(sandbox.blocked_count(Some("lua main_state write")), 4);
}
