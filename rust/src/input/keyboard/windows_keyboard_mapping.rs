//! Fixed aliases for JIS keys missing from GLFW's Windows scancode table.

use super::keys;

pub const RO: i32 = keys::WORLD_1;
pub const YEN: i32 = keys::BACKSLASH;
pub const NONCONVERT: i32 = 244;
pub const CONVERT: i32 = 245;

const GLFW_KEY_UNKNOWN: i32 = -1;
const GLFW_KEY_BACKSLASH: i32 = 92;
const GLFW_KEY_WORLD_1: i32 = 161;

const RO_SCAN: i32 = 0x73;
const YEN_SCAN: i32 = 0x7d;
const NONCONVERT_SCAN: i32 = 0x7b;
const CONVERT_SCAN: i32 = 0x79;

// Private callback codes, never sent to GLFW. They preserve libGDX's usual event queue and held state.
const NONCONVERT_CALLBACK: i32 = -2;
const CONVERT_CALLBACK: i32 = -3;

pub fn resolve(windows: bool, key: i32, scancode: i32) -> i32 {
    if !windows || key != GLFW_KEY_UNKNOWN {
        return key;
    }
    // Do not mask extended bits: unrelated extended keys must not become JIS keys.
    match scancode {
        RO_SCAN => GLFW_KEY_WORLD_1,
        YEN_SCAN => GLFW_KEY_BACKSLASH,
        NONCONVERT_SCAN => NONCONVERT_CALLBACK,
        CONVERT_SCAN => CONVERT_CALLBACK,
        _ => key,
    }
}

pub fn conversion_key(callback_code: i32) -> i32 {
    match callback_code {
        NONCONVERT_CALLBACK => NONCONVERT,
        CONVERT_CALLBACK => CONVERT,
        _ => keys::UNKNOWN,
    }
}

pub fn is_conversion_key(key: i32) -> bool {
    matches!(key, NONCONVERT | CONVERT)
}

/// 0 for keys without an alias
pub fn alias_bit(windows: bool, key: i32) -> i32 {
    match key {
        _ if !windows => 0,
        RO => 1,
        YEN => 2,
        NONCONVERT => 4,
        CONVERT => 8,
        _ => 0,
    }
}

pub fn alias_scancode(bit: i32) -> Option<i32> {
    match bit {
        1 => Some(RO_SCAN),
        2 => Some(YEN_SCAN),
        4 => Some(NONCONVERT_SCAN),
        8 => Some(CONVERT_SCAN),
        _ => None,
    }
}

pub fn key_name(windows: bool, key: i32) -> Option<&'static str> {
    match key {
        NONCONVERT => Some("Muhenkan"),
        CONVERT => Some("Henkan"),
        RO if windows => Some("JIS Ro"),
        YEN if windows => Some("Yen/\\"),
        _ => keys::name(key),
    }
}
