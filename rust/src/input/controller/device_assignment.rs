use crate::play_mode_config::ControllerConfig;

/// 接続した順に、同じ名前か名前のない、空いている設定を機器に割り当てる。結果は設定ごとの機器の番号
pub fn assign_devices<'a>(
    devices: impl Iterator<Item = &'a str>,
    bindings: &[ControllerConfig],
) -> Vec<Option<usize>> {
    let mut assigned = vec![None; bindings.len()];
    for (device, name) in devices.enumerate() {
        let side = (0..bindings.len()).find(|&side| {
            let binding = &bindings[side].name;
            assigned[side].is_none() && (binding.is_empty() || binding == name)
        });
        if let Some(side) = side {
            assigned[side] = Some(device);
        }
    }
    assigned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_used_for_one_side_only() {
        let bindings = |names: [&str; 2]| {
            names.map(|name| {
                let mut config = ControllerConfig::default();
                config.name = name.into();
                config
            })
        };
        let assign =
            |names: &[&str], sides| assign_devices(names.iter().copied(), &bindings(sides));
        assert_eq!(assign(&["A", "B"], ["", ""]), [Some(0), Some(1)]);
        // A device bound to one side is never used for the unnamed other side too.
        assert_eq!(assign(&["A", "B"], ["B", ""]), [Some(1), Some(0)]);
        assert_eq!(assign(&["B"], ["B", ""]), [Some(0), None]);
        assert_eq!(assign(&["A"], ["B", "C"]), [None, None]);
    }
}
