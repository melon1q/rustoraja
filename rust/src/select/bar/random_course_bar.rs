use std::sync::{RwLock, RwLockReadGuard};

use super::{read, write};
use crate::select::RandomCourseData;

/// ランダムコース選択用のバー
#[derive(Debug)]
pub struct RandomCourseBar {
    course: RwLock<RandomCourseData>,
}

impl RandomCourseBar {
    pub fn new(course: RandomCourseData) -> Self {
        Self {
            course: RwLock::new(course),
        }
    }

    pub fn course(&self) -> RwLockReadGuard<'_, RandomCourseData> {
        read(&self.course)
    }

    /// 抽選の結果を書き込む
    pub fn update_course(&self, update: impl FnOnce(&mut RandomCourseData)) {
        update(&mut write(&self.course));
    }

    /// 抽選前なので、ステージがあればプレイできるとみなす
    pub fn exists_all_songs(&self) -> bool {
        !self.course().stages.is_empty()
    }
}
