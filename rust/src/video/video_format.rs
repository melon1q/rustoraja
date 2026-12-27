/// 動画の形式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoFormat {
    Mpeg4,
    Wmv,
    Webm,
    Mpeg,
    Mpeg1Video,
    Mpeg2Video,
    Avi,
}

/// 全ての形式の拡張子
pub const EXTENSIONS: [&str; 9] = [
    ".mp4", ".m4v", ".wmv", ".webm", ".mpg", ".mpeg", ".m1v", ".m2v", ".avi",
];

impl VideoFormat {
    pub const ALL: [Self; 7] = [
        Self::Mpeg4,
        Self::Wmv,
        Self::Webm,
        Self::Mpeg,
        Self::Mpeg1Video,
        Self::Mpeg2Video,
        Self::Avi,
    ];

    pub const fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Mpeg4 => &[".mp4", ".m4v"],
            Self::Wmv => &[".wmv"],
            Self::Webm => &[".webm"],
            Self::Mpeg => &[".mpg", ".mpeg"],
            Self::Mpeg1Video => &[".m1v"],
            Self::Mpeg2Video => &[".m2v"],
            Self::Avi => &[".avi"],
        }
    }

    pub fn from_filename(filename: &str) -> Option<Self> {
        let lower = filename.to_lowercase();
        Self::ALL.into_iter().find(|format| {
            format
                .extensions()
                .iter()
                .any(|extension| lower.ends_with(extension))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_every_extension() {
        let extensions = VideoFormat::ALL
            .iter()
            .flat_map(|format| format.extensions());
        assert!(extensions.eq(&EXTENSIONS));
        assert_eq!(
            VideoFormat::from_filename("A.MPEG"),
            Some(VideoFormat::Mpeg)
        );
        assert_eq!(VideoFormat::from_filename("mp4"), None);
    }
}
