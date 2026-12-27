use super::{EffectTarget, EffectType};

const SLOTS: usize = 3;
const PARAMS: usize = 2;

/// FX スロット(LR2 の FX#0 - FX#2)の設定値(不変)。
///
/// UI スレッドで作成し、ミキサースレッドへ受け渡す。パラメータは各スロット 2 つ(p0, p1)で、
/// 0 - [`EffectSettings::PARAM_MAX`] の整数。意味は種類ごとに異なる(docs/effects.md)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EffectSettings {
    enabled: [bool; SLOTS],
    types: [EffectType; SLOTS],
    targets: [EffectTarget; SLOTS],
    params: [i32; SLOTS * PARAMS],
}

impl EffectSettings {
    pub const SLOTS: usize = SLOTS;
    pub const PARAMS: usize = PARAMS;
    pub const PARAM_MAX: i32 = 100;
    pub const DEFAULT_PARAM: i32 = 50;

    /// 全スロット無効
    pub const NONE: Self = Self {
        enabled: [false; SLOTS],
        types: [EffectType::None; SLOTS],
        targets: [EffectTarget::Master; SLOTS],
        params: [Self::DEFAULT_PARAM; SLOTS * PARAMS],
    };

    /// 保存値から作る。長さ不足・範囲外の値は正規化する。
    ///
    /// `types` と `targets` は [`EffectType`] と [`EffectTarget`] の番号、`params` は
    /// `slot * PARAMS + p` の並び。
    pub fn new(enabled: &[bool], types: &[i32], targets: &[i32], params: &[i32]) -> Self {
        Self {
            enabled: Self::sanitize_enabled(enabled),
            types: Self::sanitize_types(types).map(EffectType::of),
            targets: Self::sanitize_targets(targets).map(EffectTarget::of),
            params: Self::sanitize_params(params),
        }
    }

    pub fn sanitize_enabled(values: &[bool]) -> [bool; SLOTS] {
        sanitize(values, false, |value| value)
    }

    pub fn sanitize_types(values: &[i32]) -> [i32; SLOTS] {
        sanitize(values, 0, |value| EffectType::of(value) as i32)
    }

    pub fn sanitize_targets(values: &[i32]) -> [i32; SLOTS] {
        sanitize(values, 0, |value| EffectTarget::of(value) as i32)
    }

    pub fn sanitize_params(values: &[i32]) -> [i32; SLOTS * PARAMS] {
        sanitize(values, Self::DEFAULT_PARAM, |value| {
            value.clamp(0, Self::PARAM_MAX)
        })
    }

    pub fn is_enabled(&self, slot: usize) -> bool {
        self.enabled[slot]
    }

    pub fn effect_type(&self, slot: usize) -> EffectType {
        self.types[slot]
    }

    pub fn target(&self, slot: usize) -> EffectTarget {
        self.targets[slot]
    }

    /// 0 - [`EffectSettings::PARAM_MAX`]
    pub fn param(&self, slot: usize, param: usize) -> i32 {
        self.params[slot * PARAMS + param]
    }

    /// スロットが音を変えるか(ON かつ種類が None でない)
    pub fn is_active(&self, slot: usize) -> bool {
        self.enabled[slot] && self.types[slot] != EffectType::None
    }

    /// いずれかのスロットが音を変えるか
    pub fn is_any_active(&self) -> bool {
        (0..SLOTS).any(|slot| self.is_active(slot))
    }
}

/// 長さを `N` に揃える。足りない分は `missing` で埋める
fn sanitize<T: Copy, const N: usize>(values: &[T], missing: T, repair: impl Fn(T) -> T) -> [T; N] {
    std::array::from_fn(|i| values.get(i).map_or(missing, |&value| repair(value)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `EffectTest.settingsSanitize` の移植
    #[test]
    fn sanitizes_values() {
        let s = EffectSettings::new(&[true; 4], &[99, -1, 7], &[5], &[150, -3, 42]);
        assert_eq!(
            s.types,
            [EffectType::None, EffectType::None, EffectType::Distortion]
        );
        assert_eq!(s.targets, [EffectTarget::Master; 3]);
        assert_eq!(s.params, [100, 0, 42, 50, 50, 50]);
        assert!(!s.is_active(0) && s.is_active(2) && s.is_any_active());
        assert!(!EffectSettings::NONE.is_any_active());
        assert_eq!(
            EffectSettings::NONE,
            EffectSettings::new(&[], &[], &[], &[])
        );
    }
}
