package bms.player.beatoraja;

import java.util.HashSet;
import java.util.Set;

/** IR worker に必要な部分だけの代替。元のクラスは JavaFX がなければ読み込めない */
public class MainLoader {

	private static final Set<String> illegalSongs = new HashSet<>();

	public static void putIllegalSong(String hash) {
		illegalSongs.add(hash);
	}

	public static String[] getIllegalSongs() {
		return illegalSongs.toArray(new String[0]);
	}

	public static int getIllegalSongCount() {
		return illegalSongs.size();
	}
}
