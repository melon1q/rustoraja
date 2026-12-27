use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// 判定スレッドから描画スレッドへ受け渡せるイベント数
const EVENT_CAPACITY: usize = 1024;

/// レーンのスキン上の位置
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LogLane {
    /// プレイヤー(1P/2P 側) / Player side
    pub player: i32,
    /// スキンオフセット(KEYON タイマーと同じ番号) / Skin offset, as the KEYON timers number it
    pub offset: i32,
}

/// 押下1回分。時刻はスキンのタイマーと同じ基準(us) / One press. Times are on the skin timers' clock (us)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    pub time: i64,
    /// 離した時刻。押下中なら `None` / `None` while held
    pub release_time: Option<i64>,
    /// 判定(0:PG ... 5:空POOR)。空打ち、LN始点などは `None` / `None` for an empty press, LN start, ...
    pub judge: Option<usize>,
    /// 判定のずれ(us、正ならFAST) / Timing offset of the judgement (us, positive is FAST)
    pub fast_micro: i64,
    /// 1つ前の押下との間隔(us)。最初の押下なら `None` / Interval from the previous press (us)
    pub interval: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
struct Event {
    lane: usize,
    kind: EventKind,
}

#[derive(Debug, Clone, Copy)]
enum EventKind {
    Press {
        time: i64,
        judge: Option<usize>,
        fast_micro: i64,
    },
    Release {
        time: i64,
    },
    Judge {
        judge: usize,
        fast_micro: i64,
    },
}

/// 判定スレッドと描画スレッドで共有する部分 / The part shared by the judge and render threads
#[derive(Debug, Default)]
struct Queue {
    events: Vec<Event>,
    dropped: u64,
    /// レーン毎の、最新の押下でまだ離していないキー / Key of each lane's latest press, until released
    last_press_key: Vec<Option<usize>>,
}

impl Queue {
    fn push(&mut self, lane: usize, kind: EventKind) {
        if self.events.len() >= EVENT_CAPACITY {
            self.dropped += 1;
        } else {
            self.events.push(Event { lane, kind });
        }
    }
}

/// [`KeyPressLog`] へ記録する側。判定スレッドが持つ。知らないレーンへの記録は無視する。
///
/// The recording side of a [`KeyPressLog`], held by the judge thread. Unknown lanes are ignored.
#[derive(Debug, Clone)]
pub struct KeyPressRecorder(Arc<Mutex<Queue>>);

impl KeyPressRecorder {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 押下を記録する。 Records a press.
    ///
    /// - `key`: 押されたキー。離した時の対応付けに使う。オートプレイなどでは `None` /
    ///   The pressed key, used to pair the release; `None` when there is none (autoplay)
    /// - `play_micro_time`: TIMER_PLAY からの押下時刻(us) / Press time from TIMER_PLAY (us)
    /// - `judge`: この押下で出た判定(0:PG ... 5:空POOR) / The judgement the press produced
    /// - `fast_micro`: 判定のずれ(us、正ならFAST) / Timing offset of the judgement
    pub fn record_press(
        &self,
        lane: usize,
        key: Option<usize>,
        play_micro_time: i64,
        judge: Option<usize>,
        fast_micro: i64,
    ) {
        let mut queue = self.lock();
        let Some(last_key) = queue.last_press_key.get_mut(lane) else {
            return;
        };
        *last_key = key;
        let kind = EventKind::Press {
            time: play_micro_time,
            judge,
            fast_micro,
        };
        queue.push(lane, kind);
    }

    /// 離したことを記録する。直前の押下と同じキーの時だけ、その押下の離し時刻になる。
    ///
    /// Records a release. It becomes the release time of the latest press only when the same key
    /// made that press.
    pub fn record_release(&self, lane: usize, key: usize, play_micro_time: i64) {
        let mut queue = self.lock();
        if let Some(last_key) = queue.last_press_key.get_mut(lane)
            && *last_key == Some(key)
        {
            *last_key = None;
            let time = play_micro_time;
            queue.push(lane, EventKind::Release { time });
        }
    }

    /// 押下の後で出た判定を、そのレーンの最新の押下に付ける。押下の処理中に判定しない判定方式
    /// (Angolmois など、判定エンジンが後でまとめて判定するもの)が使う。既に判定がある押下は変えない。
    ///
    /// Attaches a judgement made after the press to the lane's latest press. Rules that do not judge
    /// while handling the press (such as Angolmois, whose engine judges later in a batch) use this.
    /// A press that already has a judgement keeps it.
    pub fn record_deferred_judge(&self, lane: usize, judge: usize, fast_micro: i64) {
        let mut queue = self.lock();
        if lane < queue.last_press_key.len() {
            queue.push(lane, EventKind::Judge { judge, fast_micro });
        }
    }
}

#[derive(Debug, Clone)]
struct Lane {
    position: LogLane,
    /// 直近の押下のリングバッファ / Ring buffer of the latest presses
    slots: [Option<KeyPress>; KeyPressLog::SLOTS],
    press_count: u64,
    counts: [u64; KeyPressLog::COUNT_KINDS],
}

impl Lane {
    fn new(position: LogLane) -> Self {
        Self {
            position,
            slots: [None; KeyPressLog::SLOTS],
            press_count: 0,
            counts: [0; KeyPressLog::COUNT_KINDS],
        }
    }

    fn latest_slot(&self) -> Option<usize> {
        let latest = self.press_count.checked_sub(1)?;
        Some((latest % KeyPressLog::SLOTS as u64) as usize)
    }

    fn latest(&mut self) -> Option<&mut KeyPress> {
        let slot = self.latest_slot()?;
        self.slots[slot].as_mut()
    }

    fn press(&mut self, time: i64, judge: Option<usize>, fast_micro: i64) {
        let interval = self.latest().map(|last| time.wrapping_sub(last.time));
        self.press_count += 1;
        self.counts[KeyPressLog::COUNT_PRESS] += 1;
        match judge {
            Some(judge) => self.count_judge(judge, fast_micro),
            None => self.counts[KeyPressLog::COUNT_EMPTY] += 1,
        }
        if let Some(slot) = self.latest_slot() {
            self.slots[slot] = Some(KeyPress {
                time,
                release_time: None,
                judge,
                fast_micro,
                interval,
            });
        }
    }

    fn judge_latest(&mut self, judge: usize, fast_micro: i64) {
        if let Some(press) = self.latest()
            && press.judge.is_none()
        {
            press.judge = Some(judge);
            press.fast_micro = fast_micro;
            self.counts[KeyPressLog::COUNT_EMPTY] -= 1;
            self.count_judge(judge, fast_micro);
        }
    }

    fn count_judge(&mut self, judge: usize, fast_micro: i64) {
        self.counts[KeyPressLog::COUNT_JUDGE + judge] += 1;
        if judge > 0 {
            let side = if fast_micro > 0 {
                KeyPressLog::COUNT_FAST
            } else {
                KeyPressLog::COUNT_SLOW
            };
            self.counts[side] += 1;
        }
    }
}

/// レーンごとの打鍵ログ。判定スレッドが [`KeyPressRecorder`] で入力イベントの時刻のまま記録し、
/// 描画スレッドが1フレームに1回 [`KeyPressLog::drain`] で取り込んで、スキン向けの表示状態
/// (レーン毎のリングバッファ)に反映する。表示状態は描画スレッドだけが読み書きするので、
/// 同じフレームの描画中はすべての読み出しが一貫する。
///
/// Per-lane key press log. The judge thread records presses through a [`KeyPressRecorder`] with their
/// input event times, and the render thread takes them in once per frame with [`KeyPressLog::drain`],
/// applying them to the skin-facing state (a ring buffer per lane). Only the render thread touches
/// that state, so every read during one frame's drawing sees the same values.
#[derive(Debug)]
pub struct KeyPressLog {
    queue: KeyPressRecorder,
    /// 取り込み中のイベント。キューのバッファと入れ替えて使い回す / Swapped with the queue's buffer
    draining: Vec<Event>,
    lanes: Vec<Lane>,
    /// 直近の押下のレーンと時刻 / Lane and time of the latest presses
    history: VecDeque<(usize, i64)>,
    total_press_count: u64,
    change_count: u64,
    layout_version: u32,
    epoch: u64,
}

impl Default for KeyPressLog {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyPressLog {
    /// レーン毎に保持する直近の押下数 / Recent presses kept per lane
    pub const SLOTS: usize = 16;

    /// 集計の種類: 押下数 / Count kind: presses
    pub const COUNT_PRESS: usize = 0;
    /// 集計の種類: 判定の付かなかった押下 / Count kind: presses without a judgement
    pub const COUNT_EMPTY: usize = 1;
    /// 集計の種類: 判定 j の押下は `COUNT_JUDGE + j` / Count kind: presses judged j are `COUNT_JUDGE + j`
    pub const COUNT_JUDGE: usize = 2;
    /// 集計の種類: PG以外でずれが正(FAST)の押下 / Count kind: non-PG presses with a positive offset (FAST)
    pub const COUNT_FAST: usize = 8;
    /// 集計の種類: PG以外でずれが0以下(SLOW)の押下 / Count kind: non-PG presses with an offset of zero or less (SLOW)
    pub const COUNT_SLOW: usize = 9;
    /// 集計の種類の数 / Number of count kinds
    pub const COUNT_KINDS: usize = 10;

    /// 押下時刻の履歴の容量(秒間打鍵数に使う) / Capacity of the press time history used for hits per window
    pub const HISTORY: usize = 4096;

    pub fn new() -> Self {
        Self {
            queue: KeyPressRecorder(Arc::default()),
            draining: Vec::new(),
            lanes: Vec::new(),
            history: VecDeque::new(),
            total_press_count: 0,
            change_count: 0,
            layout_version: 0,
            epoch: next_epoch(),
        }
    }

    /// 判定スレッドに渡す、記録する側 / The recording side, for the judge thread
    pub fn recorder(&self) -> KeyPressRecorder {
        self.queue.clone()
    }

    /// レーン構成を設定し、記録を空にする。 Sets the lane layout and clears the log.
    pub fn configure(&mut self, lanes: impl IntoIterator<Item = LogLane>) {
        self.lanes = lanes.into_iter().map(Lane::new).collect();
        self.layout_version += 1;
        self.reset();
    }

    /// レーン構成の版。[`KeyPressLog::configure`] のたびに増える。[`KeyPressLog::find_lane`] の結果を
    /// キャッシュする側が、作り直しの要否を判断するのに使う。
    ///
    /// Version of the lane layout, bumped by every [`KeyPressLog::configure`]. Callers that cache
    /// [`KeyPressLog::find_lane`] results use it to tell when to look the lane up again.
    pub fn layout_version(&self) -> u32 {
        self.layout_version
    }

    /// 記録を空にする(レーン構成は保つ)。 Clears the log and keeps the lane layout.
    pub fn reset(&mut self) {
        for lane in &mut self.lanes {
            *lane = Lane::new(lane.position);
        }
        self.history.clear();
        self.total_press_count = 0;
        self.change_count += 1;
        self.epoch = next_epoch();
        let mut queue = self.queue.lock();
        queue.events.clear();
        queue.dropped = 0;
        queue.last_press_key.clear();
        queue.last_press_key.resize(self.lanes.len(), None);
    }

    /// 溜まったイベントを表示状態へ反映する。1フレームに1回、スキンの描画前に呼ぶ。
    /// 反映したイベント数を返す。
    ///
    /// Applies the pending events to the skin-facing state. Call it once per frame, before the skin
    /// draws. Returns the number of events applied.
    ///
    /// `play_timer_micro` は TIMER_PLAY の値(us)。押下時刻をスキンのタイマーと同じ基準に換算するのに使う /
    /// is the TIMER_PLAY value (us), used to put press times on the skin timers' clock.
    pub fn drain(&mut self, play_timer_micro: i64) -> usize {
        // 判定スレッドを待たせないよう、バッファの入れ替えの間だけロックする
        std::mem::swap(&mut self.queue.lock().events, &mut self.draining);
        let applied = self.draining.len();
        for Event { lane: index, kind } in self.draining.drain(..) {
            let lane = &mut self.lanes[index];
            match kind {
                EventKind::Press {
                    time,
                    judge,
                    fast_micro,
                } => {
                    let time = play_timer_micro.wrapping_add(time);
                    lane.press(time, judge, fast_micro);
                    if self.history.len() == Self::HISTORY {
                        self.history.pop_front();
                    }
                    self.history.push_back((index, time));
                    self.total_press_count += 1;
                }
                EventKind::Release { time } => {
                    if let Some(press) = lane.latest() {
                        press.release_time = Some(play_timer_micro.wrapping_add(time));
                    }
                }
                EventKind::Judge { judge, fast_micro } => lane.judge_latest(judge, fast_micro),
            }
        }
        if applied > 0 {
            self.change_count += 1;
        }
        applied
    }

    /// 表示状態の変更番号。押下などを反映するたび、またリセットのたびに増える。値をキャッシュする側が、
    /// 計算し直しの要否を判断するのに使う。
    ///
    /// Change number of the skin-facing state, bumped whenever a drain applies something and on every
    /// reset. Callers that cache derived values use it to tell when to recompute.
    pub fn change_count(&self) -> u64 {
        self.change_count
    }

    /// 記録の世代。記録が空になるたび([`KeyPressLog::configure`] と [`KeyPressLog::reset`])に変わり、
    /// 他のログとも重ならない。
    ///
    /// Generation of the log. It changes whenever the log is cleared ([`KeyPressLog::configure`] and
    /// [`KeyPressLog::reset`]), and no two logs share one.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// レーンの集計値。`kind` は `COUNT_*`。無ければ 0 / A count on the lane, 0 when there is none
    pub fn count(&self, lane: usize, kind: usize) -> u64 {
        let count = self.lanes.get(lane).and_then(|lane| lane.counts.get(kind));
        count.copied().unwrap_or(0)
    }

    /// レーンの累計押下数 / Presses on the lane so far
    pub fn press_count(&self, lane: usize) -> u64 {
        self.lanes.get(lane).map_or(0, |lane| lane.press_count)
    }

    /// 全レーンの累計押下数 / Presses on all lanes so far
    pub fn total_press_count(&self) -> u64 {
        self.total_press_count
    }

    /// 最新の押下が入っているスロット / Slot holding the latest press
    pub fn latest_slot(&self, lane: usize) -> Option<usize> {
        self.lanes.get(lane)?.latest_slot()
    }

    /// スロットの押下 / The press in the slot
    pub fn press(&self, lane: usize, slot: usize) -> Option<&KeyPress> {
        self.lanes.get(lane)?.slots.get(slot)?.as_ref()
    }

    /// 直前2回の押下の間隔(us) / Interval between the last two presses (us)
    pub fn last_interval(&self, lane: usize) -> Option<i64> {
        self.press(lane, self.latest_slot(lane)?)?.interval
    }

    /// 通し番号 `seq` の押下のレーンと時刻。`seq` は 0 から [`KeyPressLog::total_press_count`] - 1 で、
    /// 直近 [`KeyPressLog::HISTORY`] 件まで読める。
    ///
    /// Lane and time of press number `seq`, which runs from 0 to [`KeyPressLog::total_press_count`] - 1.
    /// The last [`KeyPressLog::HISTORY`] presses can be read.
    pub fn history(&self, seq: u64) -> Option<(usize, i64)> {
        let first = self.total_press_count - self.history.len() as u64;
        let index = usize::try_from(seq.checked_sub(first)?).ok()?;
        self.history.get(index).copied()
    }

    /// 指定時刻より後の全レーンの押下数。直近 [`KeyPressLog::HISTORY`] 件までを数える。
    ///
    /// Presses on all lanes after the given time, counting at most the last [`KeyPressLog::HISTORY`].
    pub fn count_presses_after(&self, time_micro: i64) -> usize {
        let times = self.history.iter().rev().map(|&(_, time)| time);
        times.take_while(|&time| time > time_micro).count()
    }

    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    /// レーンの位置 / Where the lane is
    pub fn lane(&self, lane: usize) -> Option<LogLane> {
        self.lanes.get(lane).map(|lane| lane.position)
    }

    /// プレイヤー側とスキンオフセットからレーン番号を引く。
    /// Looks up the lane for a player side and skin offset.
    pub fn find_lane(&self, position: LogLane) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.position == position)
    }

    /// キューが溢れて捨てたイベント数 / Events dropped because the queue was full
    pub fn dropped_events(&self) -> u64 {
        self.queue.lock().dropped
    }
}

fn next_epoch() -> u64 {
    static EPOCH: AtomicU64 = AtomicU64::new(0);
    EPOCH.fetch_add(1, Ordering::Relaxed)
}

/// `KeyPressLogTest.java` のうち、ログ単体の部分の移植
#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    const SLOTS: usize = KeyPressLog::SLOTS;
    const HISTORY: usize = KeyPressLog::HISTORY;

    fn log(lanes: i32) -> (KeyPressLog, KeyPressRecorder) {
        let mut log = KeyPressLog::new();
        log.configure((0..lanes).map(|offset| LogLane { player: 0, offset }));
        let recorder = log.recorder();
        (log, recorder)
    }

    #[test]
    fn ring_buffer() {
        let (mut log, recorder) = log(2);
        assert_eq!((log.latest_slot(0), log.press(0, 0)), (None, None));
        let presses = SLOTS + 4;
        let judge = |press: usize| press.is_multiple_of(3).then_some(0);
        for i in 0..presses {
            recorder.record_press(0, Some(3), 1_000 * i as i64, judge(i), 0);
        }
        assert_eq!(log.press_count(0), 0, "invisible before the drain");
        assert_eq!(log.drain(5_000_000), presses);
        let presses64 = presses as u64;
        assert_eq!((log.press_count(0), log.press_count(1)), (presses64, 0));
        assert_eq!(log.total_press_count(), presses64);
        assert_eq!(log.latest_slot(0), Some((presses - 1) % SLOTS));
        for slot in 0..SLOTS {
            let press = if slot < presses % SLOTS {
                SLOTS + slot
            } else {
                slot
            };
            let logged = log.press(0, slot).unwrap();
            assert_eq!(logged.time, 5_000_000 + 1_000 * press as i64);
            assert_eq!(logged.judge, judge(press));
        }
        assert_eq!(
            (log.last_interval(0), log.last_interval(1)),
            (Some(1_000), None)
        );
        assert!(log.press(5, 0).is_none() && log.press(0, SLOTS).is_none());
        recorder.record_press(9, Some(0), 0, Some(0), 0);
        assert_eq!(log.drain(0), 0, "unknown lanes are ignored");
    }

    #[test]
    fn release_pairing() {
        let (mut log, recorder) = log(1);
        let mut released = |key, time| {
            recorder.record_release(0, key, time);
            log.drain(0);
            log.press(0, 0).and_then(|press| press.release_time)
        };
        recorder.record_press(0, Some(1), 100, None, 0);
        // 別のキーを離しても押下は続く / releasing another key keeps the press held
        assert_eq!(released(2, 150), None);
        assert_eq!(released(1, 200), Some(200));
        assert_eq!(
            released(1, 300),
            Some(200),
            "a second release changes nothing"
        );
    }

    #[test]
    fn overflow_and_reset() {
        let (mut log, recorder) = log(1);
        for i in 0..1100 {
            recorder.record_press(0, Some(0), i, None, 0);
        }
        assert_eq!(log.dropped_events(), 1100 - 1024);
        assert_eq!((log.drain(0), log.press_count(0)), (1024, 1024));
        recorder.record_press(0, Some(0), 5, None, 0);
        log.reset();
        assert_eq!((log.drain(0), log.press_count(0)), (0, 0));
        assert_eq!((log.dropped_events(), log.latest_slot(0)), (0, None));
    }

    #[test]
    fn concurrent_hand_off() {
        const TOTAL: u64 = 200_000;
        let (mut log, recorder) = log(4);
        thread::scope(|scope| {
            scope.spawn(move || {
                for i in 0..TOTAL as usize {
                    recorder.record_press(i % 4, Some(i % 4), i as i64, Some(i % 6), i as i64);
                    if i & 255 == 0 {
                        thread::yield_now();
                    }
                }
            });
            let mut last_time = [i64::MIN; 4];
            while log.total_press_count() + log.dropped_events() < TOTAL {
                log.drain(0);
                for (lane, last_time) in last_time.iter_mut().enumerate() {
                    let Some(slot) = log.latest_slot(lane) else {
                        continue;
                    };
                    let press = log.press(lane, slot).unwrap();
                    assert!(press.time % 4 == lane as i64 && press.time >= *last_time);
                    assert_eq!(press.judge, Some(press.time as usize % 6));
                    assert_eq!(press.fast_micro, press.time);
                    *last_time = press.time;
                }
            }
        });
        assert_eq!(log.total_press_count() + log.dropped_events(), TOTAL);
    }

    #[test]
    fn totals() {
        const JUDGE: usize = KeyPressLog::COUNT_JUDGE;
        let (mut log, recorder) = log(2);
        let change = log.change_count();
        for (lane, time, judge, fast) in [
            (0, 1_000, None, 0),         // 空打ち / empty
            (0, 3_000, Some(0), 2_000),  // PG
            (0, 3_500, Some(1), 4_000),  // GR FAST
            (0, 9_000, Some(3), -1_000), // BD SLOW
            (0, 9_200, Some(2), 0),      // GD, ずれ0はSLOW / zero offset is SLOW
            (1, 9_100, Some(5), 1),      // 空POOR FAST / empty POOR FAST
        ] {
            recorder.record_press(lane, Some(lane), time, judge, fast);
        }
        assert_eq!(
            log.change_count(),
            change,
            "recording alone changes nothing"
        );
        log.drain(0);
        let after_drain = log.change_count();
        assert_ne!(after_drain, change);
        log.drain(0);
        assert_eq!(log.change_count(), after_drain, "nor does an empty drain");

        let counts = |log: &KeyPressLog, lane| -> Vec<u64> {
            let kinds = 0..KeyPressLog::COUNT_KINDS;
            kinds.map(|kind| log.count(lane, kind)).collect()
        };
        assert_eq!(counts(&log, 0), [5, 1, 1, 1, 1, 1, 0, 0, 1, 2]);
        assert_eq!(counts(&log, 1), [1, 0, 0, 0, 0, 0, 0, 1, 1, 0]);
        assert_eq!(
            (log.count(0, KeyPressLog::COUNT_KINDS), log.count(7, 0)),
            (0, 0)
        );

        let interval = |slot| log.press(0, slot).unwrap().interval;
        assert_eq!(
            [0, 1, 2, 4].map(interval),
            [None, Some(2_000), Some(500), Some(200)]
        );
        assert_eq!(
            [8_999, 9_200, 0].map(|time| log.count_presses_after(time)),
            [3, 0, 6]
        );

        // 後から付く判定は空打ちの数を判定の数へ移す / a deferred judgement moves the press from empty to judged
        recorder.record_press(1, Some(1), 9_500, None, 0);
        log.drain(0);
        assert_eq!(log.count(1, KeyPressLog::COUNT_EMPTY), 1);
        recorder.record_deferred_judge(1, 1, -3_000);
        recorder.record_deferred_judge(1, 2, 3_000); // 既に判定のある押下は変えない / a judged press keeps its judgement
        log.drain(0);
        assert_eq!(log.count(1, KeyPressLog::COUNT_EMPTY), 0);
        assert_eq!((log.count(1, JUDGE + 1), log.count(1, JUDGE + 2)), (1, 0));
        assert_eq!(log.count(1, KeyPressLog::COUNT_SLOW), 1);

        let before_reset = log.change_count();
        log.reset();
        assert_ne!(log.change_count(), before_reset);
        assert_eq!(log.count(0, KeyPressLog::COUNT_PRESS), 0);
        assert_eq!(log.count_presses_after(i64::MIN), 0);
    }

    #[test]
    fn history_keeps_the_latest_presses() {
        let (mut log, recorder) = log(1);
        let total = HISTORY + 100;
        for i in 0..total {
            recorder.record_press(0, Some(0), i as i64, None, 0);
            if i % 500 == 0 {
                log.drain(0);
            }
        }
        log.drain(0);
        assert_eq!(log.total_press_count(), total as u64);
        assert_eq!(log.count_presses_after(-1), HISTORY);
        assert_eq!(log.count_presses_after(HISTORY as i64 + 89), 10);
        assert_eq!(
            [99, 100].map(|seq| log.history(seq)),
            [None, Some((0, 100))]
        );
        assert_eq!(log.history(total as u64), None);
    }

    #[test]
    fn epochs_are_not_shared() {
        let (mut first, _) = log(1);
        let (second, _) = log(1);
        let before = first.epoch();
        assert_ne!(before, second.epoch());
        first.reset();
        assert!(first.epoch() != before && first.epoch() != second.epoch());
    }
}
