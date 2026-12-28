use crate::ir::ranking_data::RankingState;
use crate::ir::{RankingData, RankingTarget};
use crate::main_context::MainContext;
use crate::play::target_property::{RivalScore, TargetContext, TargetProperty, course_rival_score};
use crate::{CourseData, ScoreData};

/// ターゲットのスコアを、プレイ中の曲かコースから求める
impl MainContext {
    /// 自己ベスト。標準でないルールではそのルールのもの
    fn best_score(&self) -> Option<ScoreData> {
        let model = self.resource.model.as_deref()?;
        let selection = self.resource.primary_scoring_selection();
        let play_data = &self.library.play_data;
        if selection.is_standard() {
            return play_data.read_score_data(model, self.player.lnmode);
        }
        let mode = model.contains_undefined_long_note().then(|| model.lntype());
        play_data.read_rule_best(selection.effective, &model.sha256, mode.unwrap_or(0))
    }

    /// 演奏中の譜面のターゲットのスコア。`scoring` は標準でないルールのスコア
    pub fn target_score(&self, scoring: Option<&ScoreData>) -> Option<ScoreData> {
        let resource = &self.resource;
        let lnmode = self.player.lnmode;
        let model = resource.model.as_ref().map(|model| model.total_notes());
        let notes = resource.song.as_ref().map_or(0, |song| song.notes);
        let rivals = self.rivals.rivals();
        let rivals = rivals.iter().map(|rival| RivalScore {
            name: rival.information.name.clone().unwrap_or_default(),
            score: resource
                .song
                .as_ref()
                .and_then(|song| rival.read_score(song, lnmode)),
        });
        let ranking = resource.ranking.as_ref().map(|ranking| ranking.get());
        let ranking = ranking.filter(|ranking| ranking.state == RankingState::Finish);
        TargetProperty::from_id(&self.player.targetid).score(&TargetContext {
            notes: model.map_or(notes, |notes| notes as i32),
            scoring,
            is_standard: resource.primary_scoring_selection().is_standard(),
            best: self.best_score().as_ref(),
            rivals: &rivals.collect::<Vec<_>>(),
            ranking: ranking.as_deref(),
        })
    }

    /// IR のターゲットを決めるのに要るランキングを、まだなら取得し始める。
    /// 取得し終えたら [`target_score`](Self::target_score) を呼び直す
    pub fn request_target_ranking(&self) -> bool {
        let resource = &self.resource;
        let is_ir = TargetProperty::from_id(&self.player.targetid).uses_ranking();
        let (Some(ranking), Some(song), Some(ir)) =
            (&resource.ranking, &resource.song, self.ir.first())
        else {
            return false;
        };
        if !is_ir
            || !resource.primary_scoring_selection().is_standard()
            || ranking.get().state == RankingState::Finish
        {
            return false;
        }
        ranking.load(
            ir,
            &self.rivals,
            RankingTarget::song(song),
            self.best_score(),
        );
        true
    }

    /// コースのターゲットのスコア。`best` はプレイ前の自己ベスト
    pub fn course_target_score(
        &self,
        best: &ScoreData,
        ranking: Option<&RankingData>,
    ) -> ScoreData {
        let resource = &self.resource;
        let models = resource.course_models.iter().flatten().flatten();
        let notes = resource.course_score.as_ref().map(|score| score.notes);
        let notes = notes.unwrap_or_else(|| models.map(|model| model.total_notes() as i32).sum());
        let lnmode = self.player.lnmode;
        let songs = |course: &CourseData| course.songs.clone();
        let songs = resource.course.as_deref().map(songs).unwrap_or_default();
        let rivals = self.rivals.rivals();
        let rivals = rivals.iter().map(|rival| {
            let scores = songs
                .iter()
                .map(|song| rival.read_score(song.as_ref()?, lnmode));
            RivalScore {
                name: rival.information.name.clone().unwrap_or_default(),
                score: course_rival_score(&scores.collect::<Vec<_>>()),
            }
        });
        TargetProperty::from_id(&self.player.targetid).course_score(&TargetContext {
            notes,
            scoring: None,
            is_standard: true,
            best: Some(best),
            rivals: &rivals.collect::<Vec<_>>(),
            ranking: ranking.filter(|ranking| ranking.state == RankingState::Finish),
        })
    }
}
