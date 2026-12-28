use crate::Resolution;
use crate::config::{DisplayMode, MonitorSelection};

/// 接続中のモニター
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Monitor {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_primary: bool,
    /// フルスクリーンで使える幅と高さ
    pub modes: Vec<(i32, i32)>,
}

impl Monitor {
    pub fn selection(&self) -> MonitorSelection {
        MonitorSelection {
            name: self.name.clone(),
            x: self.x,
            y: self.y,
        }
    }
}

/// 設定で選ばれたモニターの番号。同じ名前のモニターが複数あれば、位置で区別する
pub fn find_monitor(requested: Option<&MonitorSelection>, monitors: &[Monitor]) -> Option<usize> {
    let requested = requested.filter(|requested| requested.is_valid())?;
    let named: Vec<_> = (0..monitors.len())
        .filter(|&index| monitors[index].name == requested.name)
        .collect();
    if let [only] = named[..] {
        return Some(only);
    }
    let is_there =
        |index: &usize| (monitors[*index].x, monitors[*index].y) == (requested.x, requested.y);
    let exact: Vec<_> = named.into_iter().filter(is_there).collect();
    match exact[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// 起動に使うモニターの番号。選ばれたモニターがなければプライマリ
pub fn startup_monitor(
    requested: Option<&MonitorSelection>,
    monitors: &[Monitor],
) -> Option<usize> {
    let primary = || monitors.iter().position(|monitor| monitor.is_primary);
    find_monitor(requested, monitors)
        .or_else(primary)
        .or((!monitors.is_empty()).then_some(0))
}

/// モニターで選べる解像度。1つもなければ `current` だけ
pub fn resolutions(
    mode: DisplayMode,
    monitor: Option<&Monitor>,
    current: Resolution,
) -> Vec<Resolution> {
    let is_usable = |resolution: &Resolution| {
        let (width, height) = (resolution.width(), resolution.height());
        monitor.is_none_or(|monitor| match mode {
            DisplayMode::Fullscreen => monitor.modes.contains(&(width, height)),
            _ => width <= monitor.width && height <= monitor.height,
        })
    };
    let usable: Vec<_> = Resolution::ALL.into_iter().filter(is_usable).collect();
    if usable.is_empty() {
        vec![current]
    } else {
        usable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, is_primary: bool) -> Monitor {
        Monitor {
            name: name.into(),
            x,
            width: 1920,
            height: 1080,
            is_primary,
            modes: vec![(1280, 720), (1920, 1080), (1234, 567)],
            ..Monitor::default()
        }
    }

    /// `StartupMonitorTest` の移植
    #[test]
    fn monitors_are_matched_by_name_and_position() {
        let monitors = [
            monitor("A", 1920, false),
            monitor("B", 0, true),
            monitor("B", -1920, false),
        ];
        let select = |name, x| Some(monitor(name, x, false).selection());
        let find =
            |requested: Option<MonitorSelection>| find_monitor(requested.as_ref(), &monitors);
        assert_eq!(find(None), None);
        assert_eq!(find(select("A", 5)), Some(0), "a unique name is enough");
        assert_eq!(find(select("B", -1920)), Some(2));
        assert_eq!(find(select("B", 7)), None, "ambiguous");
        let start =
            |requested: Option<MonitorSelection>| startup_monitor(requested.as_ref(), &monitors);
        assert_eq!(start(select("B", 7)), Some(1));
        assert_eq!(start(select("C", 0)), Some(1));
        assert_eq!(startup_monitor(None, &[]), None);
        assert_eq!(startup_monitor(None, &monitors[2..]), Some(0));
    }

    #[test]
    fn resolutions_fit_the_monitor() {
        let monitor = monitor("A", 0, true);
        let list = |mode, monitor| resolutions(mode, monitor, Resolution::Xga);
        let fullscreen = list(DisplayMode::Fullscreen, Some(&monitor));
        assert_eq!(fullscreen, [Resolution::Hd, Resolution::FullHd]);
        let window = list(DisplayMode::Window, Some(&monitor));
        assert!(window.contains(&Resolution::FullHd) && !window.contains(&Resolution::Wuxga));
        assert_eq!(list(DisplayMode::Window, None), Resolution::ALL);
        let tiny = Monitor::default();
        assert_eq!(list(DisplayMode::Window, Some(&tiny)), [Resolution::Xga]);
    }
}
