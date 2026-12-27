use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{ResourceCheck, SongInformation, SongReview};
use crate::Validatable;
use crate::bms::model::{BmsModel, LongNoteType, NoteKind, TimeLine};
use crate::java_text::parse_int;
use crate::play::BmsPlayerRule;

/// 楽曲データ
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SongData {
    /// 楽曲タイトル
    pub title: String,
    /// 楽曲サブタイトル
    pub subtitle: String,
    /// 楽曲ジャンル
    pub genre: String,
    /// 楽曲アーティスト名
    pub artist: String,
    /// 楽曲サブアーティスト名
    pub subartist: String,
    pub favorite: i32,
    #[serde(rename = "songReview")]
    song_review: Option<SongReview>,
    /// 譜面の場所。同じ譜面が複数の場所にあることがある
    #[serde(rename = "path")]
    pub paths: Vec<String>,
    pub tag: String,
    pub md5: String,
    sha256: String,
    pub url: Option<String>,
    pub appendurl: Option<String>,
    pub ipfs: Option<String>,
    pub appendipfs: Option<String>,
    pub date: i32,
    pub adddate: i32,
    pub level: i32,
    pub mode: i32,
    pub feature: i32,
    pub difficulty: i32,
    pub judge: i32,
    /// 最小BPM
    pub minbpm: i32,
    /// 最大BPM
    pub maxbpm: i32,
    /// 曲の長さ(ms)
    pub length: i32,
    pub content: i32,
    pub notes: i32,
    /// STAGEFILE path
    pub stagefile: String,
    /// BACKBMP path
    pub backbmp: String,
    /// BANNER path
    pub banner: String,
    /// PREVIEW path
    pub preview: String,
    pub folder: String,
    pub parent: String,
    pub charthash: Option<String>,
    pub org_md5: Option<Vec<String>>,
    #[serde(skip)]
    model: Option<Arc<BmsModel>>,
    #[serde(rename = "info")]
    pub information: Option<SongInformation>,
    /// A graph is temporary. Never replace the database metadata or the actual play model.
    #[serde(skip)]
    pub selection_graph: Option<SelectionGraph>,
    /// Details of missing resources, loaded on demand. `None` until loaded or when nothing is missing.
    #[serde(skip)]
    pub resource_check: Option<ResourceCheck>,
}

/// 選曲画面のグラフに使う譜面
#[derive(Debug, Clone)]
pub struct SelectionGraph {
    pub model: Arc<BmsModel>,
    pub information: Option<SongInformation>,
}

impl SongData {
    pub const FEATURE_UNDEFINEDLN: i32 = 1;
    pub const FEATURE_MINENOTE: i32 = 2;
    pub const FEATURE_RANDOM: i32 = 4;
    pub const FEATURE_LONGNOTE: i32 = 8;
    pub const FEATURE_CHARGENOTE: i32 = 16;
    pub const FEATURE_HELLCHARGENOTE: i32 = 32;
    pub const FEATURE_STOPSEQUENCE: i32 = 64;
    pub const FEATURE_SCROLL: i32 = 128;
    const FEATURE_ANY_LONG_NOTE: i32 = Self::FEATURE_UNDEFINEDLN
        | Self::FEATURE_LONGNOTE
        | Self::FEATURE_CHARGENOTE
        | Self::FEATURE_HELLCHARGENOTE;

    pub const CONTENT_TEXT: i32 = 1;
    pub const CONTENT_BGA: i32 = 2;
    pub const CONTENT_PREVIEW: i32 = 4;
    /// A referenced #WAV file is missing.
    pub const CONTENT_MISSING_SOUND: i32 = 8;
    /// A referenced #BMP file is missing.
    pub const CONTENT_MISSING_BGA: i32 = 16;
    /// #STAGEFILE, #BANNER or #BACKBMP is missing.
    pub const CONTENT_MISSING_IMAGE: i32 = 32;
    /// Resource existence has been checked (distinguishes unchecked rows of older databases).
    pub const CONTENT_RESOURCE_CHECKED: i32 = 64;
    pub const CONTENT_NOKEYSOUND: i32 = 128;
    /// Any missing resource that affects play (sound or BGA).
    pub const CONTENT_MISSING_RESOURCE: i32 =
        Self::CONTENT_MISSING_SOUND | Self::CONTENT_MISSING_BGA;

    pub const FAVORITE_SONG: i32 = 1;
    pub const FAVORITE_CHART: i32 = 2;
    pub const INVISIBLE_SONG: i32 = 4;
    pub const INVISIBLE_CHART: i32 = 8;

    pub fn from_model(model: BmsModel, contains_text: bool) -> Self {
        Self::from_model_with(model, contains_text, true)
    }

    /// `create_information`: whether to calculate derived song information now
    pub fn from_model_with(model: BmsModel, contains_text: bool, create_information: bool) -> Self {
        let mut song = Self {
            content: if contains_text { Self::CONTENT_TEXT } else { 0 },
            ..Self::default()
        };
        song.apply_model(model, create_information);
        song
    }

    pub fn set_model(&mut self, model: BmsModel) {
        self.apply_model(model, true);
    }

    fn apply_model(&mut self, mut model: BmsModel, create_information: bool) {
        BmsPlayerRule::validate(&mut model);
        self.title.clone_from(&model.title);
        self.subtitle.clone_from(&model.subtitle);
        self.genre.clone_from(&model.genre);
        self.artist.clone_from(&model.artist);
        self.subartist.clone_from(&model.subartist);
        // Selecting the same chart again refreshes the graph, not its list of locations.
        if let Some(path) = model.path()
            && !self.paths.iter().any(|known| known == path)
        {
            self.paths.push(path.into());
        }
        self.md5.clone_from(&model.md5);
        self.sha256.clone_from(&model.sha256);
        self.banner.clone_from(&model.banner);
        self.stagefile.clone_from(&model.stagefile);
        self.backbmp.clone_from(&model.backbmp);
        if self.preview.is_empty() {
            self.preview.clone_from(&model.preview);
        }
        if let Some(level) = parse_int(&model.playlevel) {
            self.level = level;
        }
        self.mode = model.mode().id();
        if self.difficulty == 0 {
            self.difficulty = model.difficulty;
        }
        self.judge = model.judgerank;
        self.minbpm = model.min_bpm() as i32;
        self.maxbpm = model.max_bpm() as i32;
        self.feature = features(&model);
        self.length = model.last_time();
        self.notes = model.total_notes() as i32;
        if !model.bga_list.is_empty() {
            self.content |= Self::CONTENT_BGA;
        }
        // 長さの割に音が少ない譜面
        let max_sounds = self.length / (50 * 1000) + 3;
        if self.length >= 30000 && model.wav_list.len() <= max_sounds as usize {
            self.content |= Self::CONTENT_NOKEYSOUND;
        }
        // 長すぎる譜面は詳細情報なしで扱う。
        self.information = create_information
            .then(|| SongInformation::new(&model).ok())
            .flatten();
        let digest = Sha256::digest(model.to_chart_string());
        self.charthash = Some(digest.iter().map(|byte| format!("{byte:02x}")).collect());
        self.model = Some(Arc::new(model));
    }

    pub fn model(&self) -> Option<&Arc<BmsModel>> {
        let graph = self.selection_graph.as_ref().map(|graph| &graph.model);
        graph.or(self.model.as_ref())
    }

    pub fn timelines(&self) -> Option<&[TimeLine]> {
        self.model().map(|model| &model.timelines[..])
    }

    pub fn information(&self) -> Option<&SongInformation> {
        let graph = self.selection_graph.as_ref();
        graph
            .and_then(|graph| graph.information.as_ref())
            .or(self.information.as_ref())
    }

    pub fn song_review(&mut self) -> &mut SongReview {
        let review = self.song_review.get_or_insert_default();
        if !self.sha256.is_empty() && review.sha256.as_ref().is_none_or(String::is_empty) {
            review.sha256 = Some(self.sha256.clone());
        }
        review
    }

    /// 評価とお気に入り。まだ設定されていなければ `None`
    pub fn review(&self) -> Option<&SongReview> {
        self.song_review.as_ref()
    }

    /// お気に入りなどのフラグ (`FAVORITE_SONG` など)
    pub fn favorite_flags(&self) -> i32 {
        self.review().map_or(0, SongReview::favorite)
    }

    pub fn set_song_review(&mut self, review: Option<SongReview>) {
        self.song_review = Some(review.unwrap_or_default());
        self.song_review();
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn set_sha256(&mut self, sha256: String) {
        if let Some(review) = &mut self.song_review {
            review.sha256 = Some(sha256.clone());
        }
        self.sha256 = sha256;
    }

    pub fn path(&self) -> Option<&str> {
        self.paths.first().map(String::as_str)
    }

    /// 最初の場所を置き換える
    pub fn set_path(&mut self, path: String) {
        match self.paths.first_mut() {
            Some(first) => *first = path,
            None => self.paths.push(path),
        }
    }

    pub fn full_title(&self) -> String {
        join_subtitle(&self.title, &self.subtitle)
    }

    pub fn full_artist(&self) -> String {
        join_subtitle(&self.artist, &self.subartist)
    }

    fn has_content(&self, flag: i32) -> bool {
        self.content & flag != 0
    }

    pub fn has_document(&self) -> bool {
        self.has_content(Self::CONTENT_TEXT)
    }

    pub fn has_bga(&self) -> bool {
        self.has_content(Self::CONTENT_BGA)
    }

    pub fn has_preview(&self) -> bool {
        self.has_content(Self::CONTENT_PREVIEW)
    }

    pub fn is_resource_checked(&self) -> bool {
        self.has_content(Self::CONTENT_RESOURCE_CHECKED)
    }

    pub fn has_missing_sound(&self) -> bool {
        self.has_content(Self::CONTENT_MISSING_SOUND)
    }

    pub fn has_missing_bga(&self) -> bool {
        self.has_content(Self::CONTENT_MISSING_BGA)
    }

    pub fn has_missing_image(&self) -> bool {
        self.has_content(Self::CONTENT_MISSING_IMAGE)
    }

    fn has_feature(&self, flags: i32) -> bool {
        self.feature & flags != 0
    }

    pub fn has_random_sequence(&self) -> bool {
        self.has_feature(Self::FEATURE_RANDOM)
    }

    pub fn has_mine_note(&self) -> bool {
        self.has_feature(Self::FEATURE_MINENOTE)
    }

    pub fn has_undefined_long_note(&self) -> bool {
        self.has_feature(Self::FEATURE_UNDEFINEDLN)
    }

    pub fn has_long_note(&self) -> bool {
        self.has_feature(Self::FEATURE_LONGNOTE)
    }

    pub fn has_charge_note(&self) -> bool {
        self.has_feature(Self::FEATURE_CHARGENOTE)
    }

    pub fn has_hell_charge_note(&self) -> bool {
        self.has_feature(Self::FEATURE_HELLCHARGENOTE)
    }

    pub fn has_any_long_note(&self) -> bool {
        self.has_feature(Self::FEATURE_ANY_LONG_NOTE)
    }

    pub fn has_stop_sequence(&self) -> bool {
        self.has_feature(Self::FEATURE_STOPSEQUENCE)
    }

    pub fn has_scroll_change(&self) -> bool {
        self.has_feature(Self::FEATURE_SCROLL)
    }

    /// 空の URL を `song` のもので埋める
    pub fn merge(&mut self, song: &Self) {
        if self.url.as_ref().is_none_or(String::is_empty) {
            self.url.clone_from(&song.url);
        }
        if self.appendurl.as_ref().is_none_or(String::is_empty) {
            self.appendurl.clone_from(&song.appendurl);
        }
    }

    /// コースなどに保存しない値を消す
    pub fn shrink(&mut self) {
        self.paths.clear();
        self.date = 0;
        self.adddate = 0;
        self.level = 0;
        self.mode = 0;
        self.feature = 0;
        self.difficulty = 0;
        self.judge = 0;
        self.minbpm = 0;
        self.maxbpm = 0;
        self.notes = 0;
        self.length = 0;
        self.folder.clear();
        self.parent.clear();
        self.preview.clear();
    }
}

fn join_subtitle(title: &str, subtitle: &str) -> String {
    if subtitle.is_empty() {
        title.into()
    } else {
        format!("{title} {subtitle}")
    }
}

fn features(model: &BmsModel) -> i32 {
    let mut feature = 0;
    for tl in &model.timelines {
        if tl.stop() > 0 {
            feature |= SongData::FEATURE_STOPSEQUENCE;
        }
        if tl.scroll != 1.0 {
            feature |= SongData::FEATURE_SCROLL;
        }
    }
    for note in model.lane_notes() {
        feature |= match &note.kind {
            NoteKind::Normal => 0,
            NoteKind::Mine { .. } => SongData::FEATURE_MINENOTE,
            NoteKind::Long(long) => match long.note_type {
                LongNoteType::Undefined => SongData::FEATURE_UNDEFINEDLN,
                LongNoteType::LongNote => SongData::FEATURE_LONGNOTE,
                LongNoteType::ChargeNote => SongData::FEATURE_CHARGENOTE,
                LongNoteType::HellChargeNote => SongData::FEATURE_HELLCHARGENOTE,
            },
        };
    }
    if model.random().is_some_and(|random| !random.is_empty()) {
        feature |= SongData::FEATURE_RANDOM;
    }
    feature
}

impl Validatable for SongData {
    fn validate(&mut self) -> bool {
        !self.title.is_empty() && !(self.md5.is_empty() && self.sha256.is_empty())
    }
}
