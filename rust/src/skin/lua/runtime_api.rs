use std::cell::Cell;
use std::time::{Duration, Instant};

use mlua::{Result, Value};

use super::current_state::read;
use super::http;
use super::state_api::Exporter;
use super::values::check_text;
use crate::external::desktop_actions;
use crate::input::keyboard::keys;

/// 続けてブラウザーを開ける間隔
const NAVIGATION_INTERVAL: Duration = Duration::from_secs(1);

/// クリックか決定のキーが押されたフレームか
fn is_user_action() -> Result<bool> {
    read(|state| {
        let devices = &state.main.devices;
        devices.just_pressed_buttons.contains(&true)
            || devices.is_key_just_pressed(keys::ENTER)
            || devices.is_key_just_pressed(keys::SPACE)
    })
}

/// ブラウザーを開く関数。プレイヤーの操作がきっかけのときだけ開く
pub fn export(exporter: Exporter, is_enabled: bool) -> Result<()> {
    let last = Cell::new(None::<Instant>);
    exporter.function("open_url", move |_, url: Value| {
        if !is_enabled || !is_user_action()? {
            return Ok(false);
        }
        let Some(url) = check_text(&url)
            .ok()
            .and_then(|url| http::validate_url(&url).ok())
        else {
            return Ok(false);
        };
        if last
            .get()
            .is_some_and(|last| last.elapsed() < NAVIGATION_INTERVAL)
        {
            return Ok(false);
        }
        last.set(Some(Instant::now()));
        Ok(desktop_actions::open_uri(url.as_str()))
    })
}
