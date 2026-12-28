use super::{JudgeEventQueue, KeyEvent, KeyInputLog};

/// ゲームのキーの状態。どの機器からの入力もここに集まる
///
/// `BMSPlayerInputProcessor` のうち、機器やウィンドウに依存しない部分
#[derive(Debug, Clone)]
pub struct KeyStates {
    enabled: bool,
    /// Menus drawn over the game take every new press.
    overlay: bool,
    pressed: [bool; Self::KEYS],
    /// 各キーの最終更新時間(us)。処理した変更は `None`
    changed_times: [Option<i64>; Self::KEYS],
    queue: JudgeEventQueue,
    /// `None` でなければ、キー入力を記録する
    log: Option<KeyLog>,
}

#[derive(Debug, Clone, Default)]
struct KeyLog {
    /// 記録する時間から引く時間(us)
    margin: i64,
    log: Vec<KeyInputLog>,
}

impl Default for KeyStates {
    fn default() -> Self {
        Self {
            enabled: true,
            overlay: false,
            pressed: [false; Self::KEYS],
            changed_times: [None; Self::KEYS],
            queue: JudgeEventQueue::default(),
            log: None,
        }
    }
}

impl KeyStates {
    /// 全モードの入力が収まる大きさにしておく
    pub const KEYS: usize = JudgeEventQueue::KEYS;

    pub fn new() -> Self {
        Self::default()
    }

    /// プレイの判定を始める。`keys` の変更は順番を保ってキューに入れる
    pub fn begin_judge(&mut self, keys: impl IntoIterator<Item = usize>, replay: bool) {
        let mut keys: Vec<_> = keys.into_iter().filter(|&key| key < Self::KEYS).collect();
        keys.sort_unstable();
        keys.dedup();
        let mut initial = self.pressed;
        if !replay {
            for &key in &keys {
                if self.changed_times[key].is_some() {
                    initial[key] = !self.pressed[key];
                }
            }
        }
        self.queue.begin(keys.iter().copied(), &initial);
        if !replay {
            for key in keys {
                if let Some(time) = self.changed_times[key] {
                    let pressed = self.pressed[key];
                    self.queue.offer(KeyEvent { key, pressed, time });
                }
            }
        }
    }

    pub fn end_judge(&mut self) {
        self.queue.end();
    }

    /// 時計の始点を変える。`log_margin_ms` があれば、記録を最初から始める
    pub fn start(&mut self, log_margin_ms: Option<i64>) {
        self.queue.synchronize_held(&self.pressed);
        self.log = log_margin_ms.map(|margin| {
            self.changed_times = [None; Self::KEYS];
            KeyLog {
                margin: margin * 1000,
                log: Vec::new(),
            }
        });
    }

    pub fn queue(&self) -> &JudgeEventQueue {
        &self.queue
    }

    pub fn queue_mut(&mut self) -> &mut JudgeEventQueue {
        &mut self.queue
    }

    /// 押されていれば `true`
    pub fn is_pressed(&self, key: usize) -> bool {
        self.pressed.get(key) == Some(&true)
    }

    /// 判定に使うキーの状態。キューを通るキーは、判定した所までの状態
    pub fn is_judged_pressed(&self, key: usize) -> bool {
        if self.queue.is_queued(key) {
            self.queue.held(key)
        } else {
            self.is_pressed(key)
        }
    }

    /// 機器の状態にかかわらず、キーの状態を変える(リプレイなど)
    pub fn set(&mut self, event: KeyEvent) {
        if event.key < Self::KEYS {
            self.pressed[event.key] = event.pressed;
            self.changed_times[event.key] = Some(event.time);
            self.queue.offer(event);
        }
    }

    /// 機器からの入力。状態が変わったら `true`
    pub fn change(&mut self, event: KeyEvent) -> bool {
        let KeyEvent { key, pressed, time } = event;
        if !self.enabled || (self.overlay && pressed) || self.is_pressed(key) == pressed {
            return false;
        }
        self.pressed[key] = pressed;
        self.changed_times[key] = Some(time);
        if let Some(log) = &mut self.log {
            let entry = KeyInputLog::new(time - log.margin, key as i32, pressed);
            log.log.push(entry);
        }
        self.queue.offer(event);
        true
    }

    /// キーの状態変更時間。変更されていないか、処理済みなら `None`
    pub fn changed_time(&self, key: usize) -> Option<i64> {
        *self.changed_times.get(key)?
    }

    /// 変更を処理済みにする。変更があれば `true`
    pub fn reset_changed_time(&mut self, key: usize) -> bool {
        let time = self.changed_times.get_mut(key);
        time.is_some_and(|time| time.take().is_some())
    }

    pub fn reset_all_changed_times(&mut self) {
        self.changed_times = [None; Self::KEYS];
    }

    /// キューの変更を処理済みにする。後に別の変更があれば何もしない
    pub fn clear_queued_time(&mut self, event: KeyEvent) {
        let KeyEvent { key, pressed, time } = event;
        if self.changed_time(key) == Some(time) && self.is_pressed(key) == pressed {
            self.changed_times[key] = None;
        }
    }

    /// 全てのキーを離した状態にする
    pub fn reset(&mut self) {
        self.pressed = [false; Self::KEYS];
        self.changed_times = [None; Self::KEYS];
        self.queue.clear();
    }

    /// ウィンドウが入力を受け取らなくなったとき、押されているキーを全て離す
    pub fn release_all(&mut self, time: i64) {
        for key in 0..Self::KEYS {
            self.change(KeyEvent {
                key,
                pressed: false,
                time,
            });
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.reset();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// `first` 以降のキーを、記録せずに離した状態にする
    pub(super) fn release_from(&mut self, first: usize) {
        self.pressed[first..].fill(false);
        self.changed_times[first..].fill(None);
    }

    pub fn set_overlay(&mut self, overlay: bool) {
        self.overlay = overlay;
    }

    /// 記録したキー入力
    pub fn log(&self) -> &[KeyInputLog] {
        self.log.as_ref().map_or(&[], |log| &log.log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: usize, pressed: bool, time: i64) -> KeyEvent {
        KeyEvent { key, pressed, time }
    }

    #[test]
    fn queued_keys_keep_their_order_and_other_keys_their_last_change() {
        let mut states = KeyStates::new();
        states.change(event(1, true, 10));
        states.begin_judge([1, 2, 300], false);
        assert!(states.is_pressed(1) && !states.is_judged_pressed(1));

        states.change(event(2, true, 20));
        states.change(event(2, false, 30));
        states.change(event(2, false, 40));
        states.change(event(5, true, 50));
        assert!(states.is_judged_pressed(5));
        let mut batch = Vec::new();
        states.queue_mut().drain(&mut batch);
        let expected = [event(1, true, 10), event(2, true, 20), event(2, false, 30)];
        assert_eq!(batch, expected);

        states.clear_queued_time(batch[1]);
        assert_eq!(states.changed_time(2), Some(30));
        states.clear_queued_time(batch[2]);
        assert_eq!(states.changed_time(2), None);
        assert!(states.reset_changed_time(5) && !states.reset_changed_time(5));
    }

    #[test]
    fn the_queue_stops_at_the_first_lost_event() {
        let mut queue = JudgeEventQueue::new(2);
        queue.begin([0], &[true]);
        assert!(queue.held(0));
        for time in 0..3 {
            queue.offer(event(0, time % 2 == 1, time));
        }
        assert!(queue.is_overflowed());
        let mut batch = vec![event(9, true, 9)];
        queue.drain(&mut batch);
        assert!(batch.is_empty());
        queue.begin([1], &[]);
        assert!(!queue.is_overflowed() && !queue.held(0) && queue.available() == 0);
        assert_eq!(queue.configured_keys().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn input_is_logged_from_the_start() {
        let mut states = KeyStates::new();
        states.change(event(0, true, 10));
        states.start(Some(1));
        assert_eq!(states.changed_time(0), None);
        states.set_overlay(true);
        states.change(event(1, true, 1500));
        states.change(event(0, false, 2500));
        let expected = [KeyInputLog::new(1500, 0, false)];
        assert_eq!(states.log(), expected);
        states.set_overlay(false);
        states.change(event(1, true, 3000));
        states.release_all(4000);
        assert!(!states.is_pressed(1));
        assert_eq!(states.log().len(), 3);
    }
}
