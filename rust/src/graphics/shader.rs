/// 画像の描き方
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Shader {
    /// 一番近い画素の色をそのまま出す
    #[default]
    Normal,
    /// 拡大・縮小するときに隣の画素と混ぜる
    Linear,
    /// 頂点ではなくシェーダーの中で隣の画素と混ぜる
    Bilinear,
    /// 動画。赤と青が入れ替わっている
    Ffmpeg,
    /// BGA のレイヤー。黒い画素を透過する
    Layer,
    /// 距離を収めたフォント
    DistanceField,
}
