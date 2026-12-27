use crate::bms::model::Mode;

/// 入力キーとレーンの対応
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneProperty {
    /// 入力キーからレーンへの対応
    key_to_lane: Vec<usize>,
    /// レーンから入力キー(複数)への対応
    lane_to_key: Vec<Vec<usize>>,
    /// レーンが何個目のスクラッチか
    lane_to_scratch: Vec<Option<usize>>,
    /// レーンからスキンに使用する番号への対応
    lane_to_skin_offset: Vec<usize>,
    /// レーンからプレイヤー番号への対応
    lane_to_player: Vec<usize>,
    /// 各スクラッチを処理する入力キー(2個ずつ)
    scratch_to_key: Vec<[usize; 2]>,
}

impl LaneProperty {
    pub fn new(mode: Mode) -> Self {
        // POPN_5K には独自の割り当てが無く、BEAT_7K のものになる
        let assigned = if mode == Mode::Popn5K {
            Mode::Beat7K
        } else {
            mode
        };
        let lanes_per_player = assigned.key() / assigned.player();
        let has_scratch = matches!(
            assigned,
            Mode::Beat5K | Mode::Beat7K | Mode::Beat10K | Mode::Beat14K
        );

        let mut property = Self {
            key_to_lane: Vec::new(),
            lane_to_key: Vec::new(),
            lane_to_scratch: Vec::new(),
            lane_to_skin_offset: Vec::new(),
            lane_to_player: (0..mode.key())
                .map(|lane| lane / (mode.key() / mode.player()))
                .collect(),
            scratch_to_key: Vec::new(),
        };
        for lane in 0..assigned.key() {
            let key = property.key_to_lane.len();
            let in_side = lane % lanes_per_player;
            // 皿は各プレイヤーの最後のレーンで、2つのキーを使う
            if has_scratch && in_side == lanes_per_player - 1 {
                property.key_to_lane.extend([lane; 2]);
                property.lane_to_key.push(vec![key, key + 1]);
                property
                    .lane_to_scratch
                    .push(Some(property.scratch_to_key.len()));
                property.lane_to_skin_offset.push(0);
                property.scratch_to_key.push([key, key + 1]);
            } else {
                property.key_to_lane.push(lane);
                property.lane_to_key.push(vec![key]);
                property.lane_to_scratch.push(None);
                property.lane_to_skin_offset.push(in_side + 1);
            }
        }
        property
    }

    pub fn key_to_lane(&self) -> &[usize] {
        &self.key_to_lane
    }

    pub fn lane_to_key(&self) -> &[Vec<usize>] {
        &self.lane_to_key
    }

    pub fn lane_to_scratch(&self) -> &[Option<usize>] {
        &self.lane_to_scratch
    }

    pub fn lane_to_skin_offset(&self) -> &[usize] {
        &self.lane_to_skin_offset
    }

    pub fn lane_to_player(&self) -> &[usize] {
        &self.lane_to_player
    }

    pub fn scratch_to_key(&self) -> &[[usize; 2]] {
        &self.scratch_to_key
    }

    /// 1P と 2P の入力キーを入れ替える(LR2 の #FLIPSIDE)。1P の入力キーで 2P のレーンを、2P の入力キーで
    /// 1P のレーンを操作する。レーン・スキン上の位置・プレイヤー番号は変えない。
    ///
    /// 入れ替えたかどうかを返す。2人用のモードでなければ何もしない
    pub fn swap_player_sides(&mut self) -> bool {
        let keys = self.key_to_lane.len();
        if !keys.is_multiple_of(2) || self.lane_to_player.last() != Some(&1) {
            return false;
        }
        // 入力キーは前半が 1P、後半が 2P で同じ数ずつ並んでいる
        let half = keys / 2;
        self.key_to_lane.rotate_left(half);
        let lane_keys = self.lane_to_key.iter_mut().flatten();
        for key in lane_keys.chain(self.scratch_to_key.iter_mut().flatten()) {
            *key = (*key + half) % keys;
        }
        true
    }
}
