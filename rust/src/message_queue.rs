use std::sync::{Arc, Mutex, PoisonError};

use crate::graphics::Color;

/// 期限を指定しないメッセージを出し続ける時間
const UNTIL_STOPPED_MS: i64 = 24 * 60 * 60 * 1000;
/// 行の間隔
pub const LINE_HEIGHT: i32 = 24;

/// メッセージを出す画面
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageScope {
    /// すべての画面
    Everywhere,
    /// 選曲画面だけ
    MusicSelect,
}

#[derive(Debug, Clone)]
struct State {
    text: String,
    until_ms: i64,
}

/// 画面の左上に出しているメッセージ
#[derive(Debug, Clone)]
pub struct Message {
    state: Arc<Mutex<State>>,
    color: Color,
    scope: MessageScope,
}

impl Message {
    fn with<T>(&self, action: impl FnOnce(&mut State) -> T) -> T {
        action(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn text(&self) -> String {
        self.with(|state| state.text.clone())
    }

    pub fn set_text(&self, text: impl Into<String>) {
        self.with(|state| state.text = text.into());
    }

    pub fn stop(&self) {
        self.with(|state| state.until_ms = -1);
    }
}

/// 描画するメッセージの一行
#[derive(Debug, Clone, PartialEq)]
pub struct MessageLine {
    pub text: String,
    pub color: Color,
    /// 一番上の行から下にずらす距離
    pub offset: i32,
}

/// メッセージ描画用クラス。時刻は1970年からのミリ秒
#[derive(Debug, Clone, Default)]
pub struct MessageQueue(Arc<Mutex<Vec<Message>>>);

impl MessageQueue {
    /// [`Message::stop`] まで出し続ける
    pub fn add_until_stopped(
        &self,
        now_ms: i64,
        text: impl Into<String>,
        color: Color,
        scope: MessageScope,
    ) -> Message {
        self.add(now_ms, text, UNTIL_STOPPED_MS, color, scope)
    }

    pub fn add(
        &self,
        now_ms: i64,
        text: impl Into<String>,
        duration_ms: i64,
        color: Color,
        scope: MessageScope,
    ) -> Message {
        let state = State {
            text: text.into(),
            until_ms: now_ms + duration_ms,
        };
        let message = Message {
            state: Arc::new(Mutex::new(state)),
            color,
            scope,
        };
        let mut messages = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        messages.push(message.clone());
        message
    }

    /// 期限の切れたメッセージを消し、残りを新しい順に返す
    pub fn lines(&self, now_ms: i64, is_music_select: bool) -> Vec<MessageLine> {
        let mut messages = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        messages.retain(|message| message.with(|state| state.until_ms >= now_ms));
        let degrees = (now_ms % 1440) as f32 / 4.0;
        let alpha = degrees.to_radians().sin() * 0.3 + 0.7;
        let lines = messages
            .iter()
            .rev()
            .zip((0..).step_by(LINE_HEIGHT as usize));
        lines
            .filter(|(message, _)| is_music_select || message.scope == MessageScope::Everywhere)
            .map(|(message, offset)| MessageLine {
                text: message.text(),
                color: Color {
                    a: alpha,
                    ..message.color
                },
                offset,
            })
            .collect()
    }

    pub fn clear(&self) {
        let mut messages = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        messages.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_messages_come_first_and_old_ones_disappear() {
        let messages = MessageQueue::default();
        messages.add(0, "old", 100, Color::RED, MessageScope::Everywhere);
        let updating =
            messages.add_until_stopped(0, "updating", Color::CYAN, MessageScope::MusicSelect);
        messages.add(0, "new", 1000, Color::GREEN, MessageScope::Everywhere);
        updating.set_text("updated");

        let texts = |now, is_music_select| {
            let lines = messages.lines(now, is_music_select).into_iter();
            lines
                .map(|line| (line.text, line.offset))
                .collect::<Vec<_>>()
        };
        let line = |text: &str, offset| (text.to_string(), offset);
        assert_eq!(texts(100, false), [line("new", 0), line("old", 48)]);
        assert_eq!(texts(101, true), [line("new", 0), line("updated", 24)]);
        updating.stop();
        assert_eq!(texts(101, true), [line("new", 0)]);
        assert_eq!(texts(1001, true), []);
        assert_eq!(messages.lines(360, true).len(), 0);
    }
}
