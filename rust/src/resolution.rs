use std::fmt;

/// 解像度
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Resolution {
    #[default]
    Sd,
    Svga,
    Xga,
    Hd,
    QuadVga,
    Fwxga,
    SxgaPlus,
    HdPlus,
    Uxga,
    WsxgaPlus,
    FullHd,
    Wuxga,
    Qxga,
    Wqhd,
    UltraHd,
}

impl Resolution {
    /// 宣言順
    pub const ALL: [Self; 15] = [
        Self::Sd,
        Self::Svga,
        Self::Xga,
        Self::Hd,
        Self::QuadVga,
        Self::Fwxga,
        Self::SxgaPlus,
        Self::HdPlus,
        Self::Uxga,
        Self::WsxgaPlus,
        Self::FullHd,
        Self::Wuxga,
        Self::Qxga,
        Self::Wqhd,
        Self::UltraHd,
    ];

    /// 設定ファイルに保存される名前(Java の `name()`)、幅、高さ
    const fn spec(self) -> (&'static str, i32, i32) {
        match self {
            Self::Sd => ("SD", 640, 480),
            Self::Svga => ("SVGA", 800, 600),
            Self::Xga => ("XGA", 1024, 768),
            Self::Hd => ("HD", 1280, 720),
            Self::QuadVga => ("QUADVGA", 1280, 960),
            Self::Fwxga => ("FWXGA", 1366, 768),
            Self::SxgaPlus => ("SXGAPLUS", 1400, 1050),
            Self::HdPlus => ("HDPLUS", 1600, 900),
            Self::Uxga => ("UXGA", 1600, 1200),
            Self::WsxgaPlus => ("WSXGAPLUS", 1680, 1050),
            Self::FullHd => ("FULLHD", 1920, 1080),
            Self::Wuxga => ("WUXGA", 1920, 1200),
            Self::Qxga => ("QXGA", 2048, 1536),
            Self::Wqhd => ("WQHD", 2560, 1440),
            Self::UltraHd => ("ULTRAHD", 3840, 2160),
        }
    }

    pub const fn name(self) -> &'static str {
        self.spec().0
    }

    pub const fn width(self) -> i32 {
        self.spec().1
    }

    pub const fn height(self) -> i32 {
        self.spec().2
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, width, height) = self.spec();
        write!(f, "{name} ({width} x {height})")
    }
}
