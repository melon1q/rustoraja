//! スクリプトを動かしている間の画面

use mlua::{Error, Result};
use scoped_tls_hkt::scoped_thread_local;

use crate::main_state::{StateMut, StateRef};

scoped_thread_local!(static STATE: for<'a> StateRef<'a>);

/// `run` の間、スクリプトから `state` を読めるようにする
pub fn enter<T>(state: StateRef, run: impl FnOnce() -> T) -> T {
    STATE.set(state, run)
}

/// 画面を読む
pub fn read<T>(run: impl FnOnce(StateRef) -> T) -> Result<T> {
    if STATE.is_set() {
        Ok(STATE.with(run))
    } else {
        Err(Error::runtime("main_state is not available here"))
    }
}

/// 画面を変える。今の描画の準備が終わってから実行する
pub fn change(run: impl FnOnce(&mut StateMut) + 'static) -> Result<()> {
    read(|state| state.main.skin_calls.defer(run))
}
