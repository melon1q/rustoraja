//! 番号とレーンや種類の対応

use super::SkinType;
use super::skin_property::*;

/// `key` はスキンでのキーの番号(0 は皿)。番号のないレーンなら `None`
fn key_timer_id(first: i32, first_extended: i32, player: usize, key: usize) -> Option<i32> {
    if player >= 2 {
        return None;
    }
    match key {
        0..10 => Some(first + (key + player * 10) as i32),
        10..100 => Some(first_extended + (key - 10 + player * 100) as i32),
        _ => None,
    }
}

pub fn bomb_timer_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(TIMER_BOMB_1P_SCRATCH, TIMER_BOMB_1P_KEY10, player, key)
}

pub fn hold_timer_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(TIMER_HOLD_1P_SCRATCH, TIMER_HOLD_1P_KEY10, player, key)
}

pub fn hcn_active_timer_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(
        TIMER_HCN_ACTIVE_1P_SCRATCH,
        TIMER_HCN_ACTIVE_1P_KEY10,
        player,
        key,
    )
}

pub fn hcn_damage_timer_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(
        TIMER_HCN_DAMAGE_1P_SCRATCH,
        TIMER_HCN_DAMAGE_1P_KEY10,
        player,
        key,
    )
}

pub fn key_on_timer_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(TIMER_KEYON_1P_SCRATCH, TIMER_KEYON_1P_KEY10, player, key)
}

pub fn key_off_timer_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(TIMER_KEYOFF_1P_SCRATCH, TIMER_KEYOFF_1P_KEY10, player, key)
}

/// 判定の値の番号に対応する、プレイヤーとスキンでのキーの番号
pub fn key_judge_value(value_id: i32) -> (i32, i32) {
    match value_id {
        VALUE_JUDGE_1P_SCRATCH..=VALUE_JUDGE_2P_KEY9 => {
            let index = value_id - VALUE_JUDGE_1P_SCRATCH;
            (index / 10, index % 10)
        }
        _ => {
            let index = value_id - VALUE_JUDGE_1P_KEY10;
            (index / 100, index % 100 + 10)
        }
    }
}

pub fn key_judge_value_id(player: usize, key: usize) -> Option<i32> {
    key_timer_id(VALUE_JUDGE_1P_SCRATCH, VALUE_JUDGE_1P_KEY10, player, key)
}

pub fn is_skin_select_type_id(id: i32) -> bool {
    skin_select_type(id).is_some()
}

pub fn skin_select_type(id: i32) -> Option<SkinType> {
    SkinType::from_id(match id {
        BUTTON_SKINSELECT_7KEY..=BUTTON_SKINSELECT_COURSE_RESULT => id - BUTTON_SKINSELECT_7KEY,
        BUTTON_SKINSELECT_24KEY..=BUTTON_SKINSELECT_24KEY_BATTLE => {
            id - BUTTON_SKINSELECT_24KEY + 16
        }
        _ => return None,
    })
}

pub fn skin_select_type_id(skin_type: SkinType) -> i32 {
    match skin_type.id() {
        id @ ..=15 => BUTTON_SKINSELECT_7KEY + id,
        id => BUTTON_SKINSELECT_24KEY + id - 16,
    }
}

/// スキン設定の項目を選ぶボタンなら、項目の番号
pub fn skin_customize_index(id: i32) -> Option<usize> {
    index_in(id, BUTTON_SKIN_CUSTOMIZE1, BUTTON_SKIN_CUSTOMIZE10)
}

/// スキン設定の項目名なら、項目の番号
pub fn skin_customize_category_index(id: i32) -> Option<usize> {
    index_in(
        id,
        STRING_SKIN_CUSTOMIZE_CATEGORY1,
        STRING_SKIN_CUSTOMIZE_CATEGORY10,
    )
}

/// スキン設定の選択肢の名前なら、項目の番号
pub fn skin_customize_item_index(id: i32) -> Option<usize> {
    index_in(
        id,
        STRING_SKIN_CUSTOMIZE_ITEM1,
        STRING_SKIN_CUSTOMIZE_ITEM10,
    )
}

fn index_in(id: i32, first: i32, last: i32) -> Option<usize> {
    (first..=last).contains(&id).then(|| (id - first) as usize)
}

pub fn is_custom_event_id(id: i32) -> bool {
    (EVENT_CUSTOM_BEGIN..=EVENT_CUSTOM_END).contains(&id)
}

pub fn is_custom_timer_id(id: i32) -> bool {
    (TIMER_CUSTOM_BEGIN..=TIMER_CUSTOM_END).contains(&id)
}

/// スキンからはカスタムタイマーのみ書き込み可能とする(組み込みタイマーはゲームプレイに影響するため)
pub fn is_timer_writable_by_skin(id: i32) -> bool {
    is_custom_timer_id(id)
}
