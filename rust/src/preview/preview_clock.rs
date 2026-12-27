/// プレビューの時計(ナノ秒)。一時停止すると止まり、シークすると進む。プレビューのタイマーはこの時計で動く。
#[derive(Debug)]
pub struct PreviewClock<F> {
    source: F,
    /// 元の時計に足す値
    offset: i64,
    /// 一時停止した時の元の時計の値。動いているときは -1。
    /// Java と同じく、元の時計が負の値を返す間は一時停止できない
    paused_at: i64,
}

impl<F: Fn() -> i64> PreviewClock<F> {
    pub fn new(source: F) -> Self {
        Self {
            source,
            offset: 0,
            paused_at: -1,
        }
    }

    pub fn now(&self) -> i64 {
        let time = if self.is_paused() {
            self.paused_at
        } else {
            (self.source)()
        };
        time.wrapping_add(self.offset)
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at >= 0
    }

    pub fn set_paused(&mut self, paused: bool) {
        if paused && !self.is_paused() {
            self.paused_at = (self.source)();
        } else if !paused && self.is_paused() {
            let elapsed = (self.source)().wrapping_sub(self.paused_at);
            self.offset = self.offset.wrapping_sub(elapsed);
            self.paused_at = -1;
        }
    }

    /// 時計を進める(一時停止中でも進む)
    pub fn skip(&mut self, nanos: i64) {
        self.offset = self.offset.wrapping_add(nanos);
    }
}
