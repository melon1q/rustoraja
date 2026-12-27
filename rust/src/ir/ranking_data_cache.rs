use std::collections::HashMap;

use sha2::{Digest, Sha256};

use super::RankingData;
use crate::CourseData;
use crate::bms::model::to_hex;
use crate::song::SongData;

/// IRアクセスデータのキャッシュ
///
/// ランキングは取得するスレッドとも共有するので、`T` には `Arc<Mutex<RankingData>>` などを使う
#[derive(Debug, Clone)]
pub struct RankingDataCache<T = RankingData> {
    /// LN MODE ごと。最後は LN MODE によらない譜面
    songs: [HashMap<String, T>; 4],
    courses: [HashMap<String, T>; 4],
}

impl<T> Default for RankingDataCache<T> {
    fn default() -> Self {
        Self {
            songs: Default::default(),
            courses: Default::default(),
        }
    }
}

/// `lnmode` で結果が変わる譜面なら、そのキャッシュ
fn cache_index(has_undefined_ln: bool, lnmode: i32) -> usize {
    if has_undefined_ln { lnmode as usize } else { 3 }
}

fn course_index(course: &CourseData, lnmode: i32) -> usize {
    let mut songs = course.songs.iter().flatten();
    cache_index(songs.any(SongData::has_undefined_long_note), lnmode)
}

/// SHA256 の分からない曲があれば `None`
fn course_hash(course: &CourseData) -> Option<String> {
    let mut digest = Sha256::new();
    for song in &course.songs {
        let sha256 = song.as_ref()?.sha256();
        if sha256.len() != 64 {
            return None;
        }
        digest.update(sha256);
    }
    for constraint in &course.constraint {
        digest.update(constraint.table_name());
    }
    Some(to_hex(&digest.finalize()))
}

impl<T> RankingDataCache<T> {
    /// 指定した楽曲データ、LN MODEに対するIRアクセスデータ
    pub fn song(&self, song: &SongData, lnmode: i32) -> Option<&T> {
        let index = cache_index(song.has_undefined_long_note(), lnmode);
        self.songs[index].get(song.sha256())
    }

    /// 指定したコースデータ、LN MODEに対するIRアクセスデータ
    pub fn course(&self, course: &CourseData, lnmode: i32) -> Option<&T> {
        self.courses[course_index(course, lnmode)].get(&course_hash(course)?)
    }

    pub fn put_song(&mut self, song: &SongData, lnmode: i32, ranking: T) {
        let index = cache_index(song.has_undefined_long_note(), lnmode);
        self.songs[index].insert(song.sha256().into(), ranking);
    }

    /// SHA256 の分からない曲があるコースは保存しない
    pub fn put_course(&mut self, course: &CourseData, lnmode: i32, ranking: T) {
        if let Some(hash) = course_hash(course) {
            self.courses[course_index(course, lnmode)].insert(hash, ranking);
        }
    }
}
