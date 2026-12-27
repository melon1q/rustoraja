//! Resolves #WAV / #BMP definitions to the files actually loaded, including the
//! conventional extension fallbacks. The audio and BGA loaders and the resource
//! checker share these rules so that "missing" always means "will not load".

use std::io;

use super::{DirectoryLookup, SongResource};

use crate::video::video_format;

/// Audio extensions tried, in order, for a #WAV definition.
pub const SOUND_EXTENSIONS: [&str; 4] = [".wav", ".flac", ".ogg", ".mp3"];
/// Picture extensions (without dot) tried for a #BMP definition.
pub const PICTURE_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "gif", "bmp", "png", "tga"];

/// Existence test for a path relative to the chart directory ('/' or '\' separated).
pub trait Lookup {
    fn exists(&self, relative_path: &str) -> io::Result<bool>;

    /// Actual relative path when only a case-insensitive match exists.
    fn fallback(&self, _name: &str) -> io::Result<Option<String>> {
        Ok(None)
    }

    /// Whether a file whose name differs only in letter case exists.
    fn exists_ignoring_case(&self, _name: &str) -> bool {
        false
    }

    /// Never enumerate a directory when the requested name already exists.
    fn find(&self, name: &str) -> io::Result<Option<String>> {
        if self.exists(name)? {
            return Ok(Some(name.into()));
        }
        let normalized = name.replace('\\', "/");
        if normalized != name && self.exists(&normalized)? {
            return Ok(Some(normalized));
        }
        if normalized.starts_with('/') || normalized.contains(':') {
            return Ok(None);
        }
        self.fallback(&normalized)
    }
}

impl<F: Fn(&str) -> io::Result<bool>> Lookup for F {
    fn exists(&self, relative_path: &str) -> io::Result<bool> {
        self(relative_path)
    }
}

/// Splits at the dot of the extension, which stays with the extension.
fn split_extension(name: &str) -> (&str, Option<&str>) {
    let separator = name.rfind(['/', '\\']);
    match name.rfind('.') {
        Some(dot) if separator.is_none_or(|separator| dot > separator) => {
            (&name[..dot], Some(&name[dot..]))
        }
        _ => (name, None),
    }
}

/// The file `name` next to a chart, falling back to a name that differs only in case or `\\`.
pub fn resolve_file(directory: &SongResource, name: &str) -> io::Result<SongResource> {
    let found = DirectoryLookup::new(directory.clone()).find(name)?;
    directory.resolve(found.as_deref().unwrap_or(name))
}

/// Candidate names for a #WAV definition: the name itself, then the same base
/// name with each other audio extension.
pub fn sound_candidates(name: &str) -> Vec<String> {
    let (base, extension) = split_extension(name);
    let extension = extension.unwrap_or_default();
    let others = SOUND_EXTENSIONS
        .iter()
        .filter(|candidate| !candidate.eq_ignore_ascii_case(extension))
        .map(|candidate| format!("{base}{candidate}"));
    std::iter::once(name.to_string()).chain(others).collect()
}

/// Returns the first existing candidate for a #WAV definition.
pub fn resolve_sound(name: &str, lookup: &impl Lookup) -> io::Result<Option<String>> {
    if name.is_empty() {
        return Ok(None);
    }
    first(sound_candidates(name), |candidate| lookup.find(candidate))
}

/// Returns the file a #BMP definition loads. A known movie/picture extension is retried against all
/// extensions of that kind, otherwise movie then picture extensions are tried.
pub fn resolve_bga(name: &str, lookup: &impl Lookup) -> io::Result<Option<String>> {
    if name.is_empty() {
        return Ok(None);
    }
    let movies = video_format::EXTENSIONS.map(|extension| &extension[1..]);
    let (base, extension) = split_extension(name);
    let candidates = |extensions: &[&str]| -> Vec<String> {
        extensions
            .iter()
            .map(|extension| format!("{base}.{extension}"))
            .collect()
    };
    if let Some(extension) = extension
        && let Some(found) = lookup.find(name)?
    {
        let extension = extension[1..].to_lowercase();
        let same_kind = [&movies[..], &PICTURE_EXTENSIONS]
            .into_iter()
            .find(|extensions| extensions.contains(&extension.as_str()));
        let exact = |name: &str| Ok(lookup.exists(name)?.then(|| name.to_string()));
        // A name with '\' or in another case is also looked up exactly, as the loaders do
        let find = |name: &str| match exact(name)? {
            Some(found) => Ok(Some(found)),
            None => exact(&name.replace('\\', "/")),
        };
        let preferred = match same_kind {
            Some(extensions) => first(candidates(extensions), find)?,
            None => None,
        };
        return Ok(Some(preferred.unwrap_or(found)));
    }
    let find = |name: &str| lookup.find(name);
    match first(candidates(&movies), find)? {
        Some(found) => Ok(Some(found)),
        None => first(candidates(&PICTURE_EXTENSIONS), find),
    }
}

fn first(
    candidates: Vec<String>,
    find: impl Fn(&str) -> io::Result<Option<String>>,
) -> io::Result<Option<String>> {
    for candidate in candidates {
        if let Some(found) = find(&candidate)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}
