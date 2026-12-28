package bms.player.beatoraja.input;

/** IR worker では使わない。入力デバイスのクラスをコンパイルするための宣言 */
public abstract class BMSPlayerInputProcessor {

	abstract void keyChanged(BMSPlayerInputDevice device, long time, int key, boolean pressed);
}
