//! 画面のスキンを、プレイヤーの設定に従って読み込む

use std::path::Path;

use super::{Skin, SkinConfig, SkinType};
use crate::main_state::{Screen, StateMut, StateRef};
use crate::play::skin_adjustment;
use crate::{MainContext, PlaySide, Validatable};

fn load_config(
    main: &MainContext,
    screen: &dyn Screen,
    kind: SkinType,
    config: &SkinConfig,
) -> Option<Skin> {
    let path = Path::new(config.path.as_deref()?);
    super::load(path, kind, &config.properties, StateRef { main, screen })
}

/// 前のプレイ中に選んだオプションとファイルを反映して読み込む。読み込めなければ、選ぶ前の設定に戻す
fn load_pending(
    main: &mut MainContext,
    screen: &dyn Screen,
    kind: SkinType,
    side: PlaySide,
) -> Option<Skin> {
    let property = &mut main.player.skin_config(kind, side)?.properties;
    let pending = property.pending_selection()?.clone();
    property.set_pending_selection(None);
    let mut candidate = main.player.skin_config(kind, side)?.clone();
    candidate.properties = candidate.properties.candidate_for(Some(&pending));
    let skin = load_config(main, screen, kind, &candidate);
    if skin.is_some() {
        let property = &mut main.player.skin_config(kind, side)?.properties;
        property.option = candidate.properties.option;
        property.file = candidate.properties.file;
    } else {
        let path = candidate.path.unwrap_or_default();
        log::warn!("Keeping previous skin settings after deferred load failed: {path}");
    }
    main.player.write(&main.config.playerpath);
    skin
}

/// 設定されたスキン
fn load_configured(
    main: &mut MainContext,
    screen: &dyn Screen,
    kind: SkinType,
    side: PlaySide,
) -> Option<Skin> {
    let config = main.player.skin_config(kind, side)?;
    if !config.validate() {
        return None;
    }
    let is_play = screen.play().is_some();
    let is_adjustable = is_play && main.resource.play_mode.is_some_and(skin_adjustment::allows);
    let pending = is_adjustable.then(|| load_pending(main, screen, kind, side));
    let mut skin = match pending.flatten() {
        Some(skin) => skin,
        None => {
            let config = main.player.skin_config(kind, side)?.clone();
            load_config(main, screen, kind, &config)?
        }
    };
    if let Some(play) = &mut skin.state.play {
        play.settings = Some((kind, side));
        let config = main.player.skin_config(kind, side)?;
        let path = config.path.clone().unwrap_or_default();
        let property = &mut config.properties;
        if skin_adjustment::migrate_legacy(&mut skin, property, &path) {
            main.player.write(&main.config.playerpath);
        } else if property.has_legacy_note_adjustment() {
            let values = property.note_adjustment();
            log::warn!("Legacy note adjustment retained but not applied: {path} {values:?}");
        }
    }
    Some(skin)
}

/// 設定されたスキンを読み込む。なければデフォルトのスキン、BATTLE なら同じレーン配置のスキンで代用する
pub fn load_for(main: &mut MainContext, screen: &dyn Screen, kind: SkinType) -> Option<Skin> {
    let side = main.resource.effective_play_side(&main.player);
    if let Some(skin) = load_configured(main, screen, kind, side) {
        return Some(skin);
    }
    let fallback = SkinConfig::default_for(kind.id());
    if let Some(skin) = load_config(main, screen, kind, &fallback) {
        return Some(skin);
    }
    let other = kind.battle_fallback()?;
    let (name, used) = (kind.name(), other.name());
    log::info!("{name} のスキンが無いため {used} のスキンを使用します");
    load_for(main, screen, other)
}

/// 読み込んだスキンを使い始める
pub fn start(skin: &mut Skin, main: &mut MainContext, screen: &mut dyn Screen) {
    skin.state.credit = Some((skin.header.name.clone(), skin.header.author.clone()));
    main.skin = skin.state.clone();
    skin.prepare(&mut StateMut { main, screen });
}
