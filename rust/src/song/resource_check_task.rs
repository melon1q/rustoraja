//! Checks a chart's resources when it is loaded for play. The result updates the
//! playing [`SongData`] (for play-screen skin properties) and corrects
//! songdata.db, which catches changes the incremental update cannot see, such as
//! files deleted from a subfolder.

use super::{
    DirectoryLookup, ResourceCheck, SongData, SongDatabaseAccessor, SongResource, resource_checker,
};
use crate::bms::model::BmsModel;

/// Details of a song's missing resources. `None` when nothing is missing or the song is unchecked.
pub fn details(song: &SongData, database: &dyn SongDatabaseAccessor) -> Option<ResourceCheck> {
    let missing = SongData::CONTENT_MISSING_RESOURCE | SongData::CONTENT_MISSING_IMAGE;
    if song.resource_check.is_some() || song.content & missing == 0 {
        return song.resource_check.clone();
    }
    let path = song.path().filter(|path| !path.is_empty())?;
    database.resource_check(path)
}

/// Checks the files next to `chart`. The caller runs this in the background and passes the result to [`apply`].
pub fn check(model: &BmsModel, chart: &SongResource) -> Option<ResourceCheck> {
    let lookup = DirectoryLookup::new(chart.parent());
    let path = chart.display_path();
    let check = resource_checker::check(model, &lookup)
        .inspect_err(|error| log::warn!("リソースチェック失敗 : {path} : {error}"))
        .ok()?;
    if !check.is_complete() {
        log::info!(
            "リソース不足 : {path} キー音 {}/{} BGA {}/{}",
            check.sound_missing_events,
            check.sound_events,
            check.bga_missing,
            check.bga_refs
        );
    }
    Some(check)
}

/// `database`: `None` when the song is not registered (e.g. drag and drop)
pub fn apply(
    song: &mut SongData,
    check: ResourceCheck,
    database: Option<&dyn SongDatabaseAccessor>,
) {
    let before = song.content;
    song.content = check.apply_content(before);
    if let (Some(database), Some(path)) = (database, song.path().filter(|path| !path.is_empty()))
        && (before != song.content || !check.is_complete())
    {
        database.set_resource_check(path, &check);
    }
    song.resource_check = (!check.is_complete()).then_some(check);
}
