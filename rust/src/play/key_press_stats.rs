use std::collections::HashMap;

use super::key_press_log::{KeyPressLog, LogLane};
use crate::PlayDataAccessor;
use crate::score_database_accessor::KeyPressCount;

/// 打鍵数の累計と今日の分。保存済みの値に、このプレイで打鍵ログが数えた押下を足して返す。
/// プレイの終わりに、まだ保存していない押下をスコアデータベースへ加える。
/// 実際に手で入力したプレイ(PLAY と PRACTICE)だけを数え、オートプレイとリプレイは数えない。
///
/// Total and today's key presses. Returns the saved counts plus the presses the key press log has
/// counted in this play, and at the end of a play adds the presses not yet saved to the score
/// database. Only plays the player inputs by hand (PLAY and PRACTICE) count; autoplay and replays do not.
#[derive(Debug, Default)]
pub struct KeyPressStats {
    saved_total: HashMap<LogLane, i64>,
    saved_today: HashMap<LogLane, i64>,
    counting: bool,
    /// 数えている打鍵ログの世代 / the epoch of the tracked log
    epoch: Option<u64>,
    /// 打鍵ログのレーンごとの、保存済みの押下数 / presses already saved, per lane of the log's current layout
    saved_from_log: Vec<i64>,
}

impl KeyPressStats {
    /// 保存済みの打鍵数を読む。プレイ開始前に描画スレッドから呼ぶ。
    ///
    /// Reads the saved counts. Call it from the render thread before the play starts.
    ///
    /// `counting` はこのプレイの押下を数えるか / whether this play's presses count
    pub fn load(&mut self, data: Option<&PlayDataAccessor>, counting: bool) {
        let read = |today_only| {
            let counts = data.map(|data| data.read_key_press_counts(today_only));
            let counts = counts.unwrap_or_default().into_iter();
            counts.map(|count| (lane_of(&count), count.count)).collect()
        };
        self.counting = counting;
        self.saved_total = read(false);
        self.saved_today = read(true);
    }

    /// レーンの打鍵数。保存済みの値に、このプレイでまだ保存していない押下を足す。
    ///
    /// Presses on a lane: the saved count plus this play's presses not saved yet.
    ///
    /// `today` は今日の分だけ(0時区切り) / today only (midnight boundary)
    pub fn count(&mut self, log: Option<&KeyPressLog>, lane: LogLane, today: bool) -> i64 {
        let saved = if today {
            &self.saved_today
        } else {
            &self.saved_total
        };
        let saved = saved.get(&lane).copied().unwrap_or(0);
        let Some(log) = log else { return saved };
        self.track(log);
        match log.find_lane(lane) {
            Some(lane) if self.counting => saved + self.unsaved(log, lane),
            _ => saved,
        }
    }

    /// まだ保存していない押下をスコアデータベースへ加える。判定スレッドを止めた後に描画スレッドから呼ぶ。
    /// 何度呼んでも、同じ押下を二度加えることはない。
    ///
    /// Adds the presses not saved yet to the score database. Call it from the render thread after the
    /// judge thread stops. Calling it again never adds the same presses twice.
    pub fn save(
        &mut self,
        data: Option<&PlayDataAccessor>,
        log: &mut KeyPressLog,
        play_timer_micro: i64,
    ) {
        if !self.counting {
            return;
        }
        log.drain(play_timer_micro);
        self.track(log);
        let mut counts = Vec::new();
        for index in 0..self.saved_from_log.len() {
            let delta = self.unsaved(log, index);
            let Some(lane) = log.lane(index).filter(|_| delta > 0) else {
                continue;
            };
            counts.push(KeyPressCount {
                side: lane.player,
                offset: lane.offset,
                count: delta,
            });
            *self.saved_total.entry(lane).or_default() += delta;
            *self.saved_today.entry(lane).or_default() += delta;
            self.saved_from_log[index] += delta;
        }
        if let Some(data) = data {
            data.add_key_press_counts(&counts);
        }
    }

    fn unsaved(&self, log: &KeyPressLog, lane: usize) -> i64 {
        log.press_count(lane) as i64 - self.saved_from_log[lane]
    }

    /// 打鍵ログの記録が空になったら(世代が変わったら)、保存済みの押下数を数え直す。
    ///
    /// When the log is cleared (its epoch moves), the saved-from-log counts start over too.
    fn track(&mut self, log: &KeyPressLog) {
        if self.epoch != Some(log.epoch()) {
            self.epoch = Some(log.epoch());
            self.saved_from_log = vec![0; log.lane_count()];
        }
    }
}

fn lane_of(count: &KeyPressCount) -> LogLane {
    LogLane {
        player: count.side,
        offset: count.offset,
    }
}

#[cfg(test)]
mod tests {
    use super::super::key_press_log::KeyPressRecorder;
    use super::*;
    use crate::Config;

    const LANE: LogLane = LogLane {
        player: 0,
        offset: 1,
    };

    fn new_log() -> KeyPressLog {
        let mut log = KeyPressLog::default();
        log.configure([
            LogLane {
                player: 0,
                offset: 0,
            },
            LANE,
        ]);
        log
    }

    fn press(log: &mut KeyPressLog, times: i64) {
        let recorder: KeyPressRecorder = log.recorder();
        for time in 0..times {
            recorder.record_press(1, Some(1), time, None, 0);
        }
        log.drain(0);
    }

    #[test]
    fn adds_the_presses_of_the_play_once() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.playerpath = directory.path().to_str().unwrap().into();
        config.playername = ".".into();
        let data = PlayDataAccessor::new(&config);
        let saved = |today| -> i64 {
            let counts = data.read_key_press_counts(today);
            counts.iter().map(|count| count.count).sum()
        };
        data.add_key_press_counts(&[KeyPressCount {
            side: 0,
            offset: 1,
            count: 10,
        }]);

        let mut stats = KeyPressStats::default();
        stats.load(Some(&data), true);
        let mut log = new_log();
        press(&mut log, 3);
        assert_eq!(stats.count(Some(&log), LANE, false), 13);
        assert_eq!(stats.count(None, LANE, true), 10);
        stats.save(Some(&data), &mut log, 0);
        stats.save(Some(&data), &mut log, 0);
        assert_eq!((saved(false), saved(true)), (13, 13));
        assert_eq!(stats.count(Some(&log), LANE, true), 13);

        // プラクティスの再開: 保存してから記録が空になる / a practice restart: saved, then the log is cleared
        log.reset();
        press(&mut log, 1);
        assert_eq!(stats.count(Some(&log), LANE, false), 14);
        stats.save(Some(&data), &mut log, 0);
        let mut log = new_log();
        press(&mut log, 4);
        stats.save(Some(&data), &mut log, 0);
        assert_eq!(saved(false), 18);

        // オートプレイとリプレイは数えない / autoplay and replays do not count
        stats.load(Some(&data), false);
        press(&mut log, 5);
        stats.save(Some(&data), &mut log, 0);
        assert_eq!(stats.count(Some(&log), LANE, false), 18);
        assert_eq!(saved(false), 18);
    }
}
