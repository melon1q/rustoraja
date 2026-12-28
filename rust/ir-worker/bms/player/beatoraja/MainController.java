package bms.player.beatoraja;

/** IR プラグインが参照する部分だけの代替。ゲーム本体は Rust 版にある */
public class MainController {

	/** 元の {@code MainController.VERSION} と同じ値 */
	public static String getVersion() {
		return "beatoraja 0.9.0";
	}
}
