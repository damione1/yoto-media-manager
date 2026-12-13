use crate::{assets::AssetStore, media::Tools, storage};
use yoto_domain::*;
pub fn import(
    tools: &Tools,
    store: &AssetStore,
    selection: &ImportSelection,
) -> Result<(MediaItem, Asset, MediaRecipe, Asset)> {
    let ImportSelection::LocalFile { path } = selection;
    if !path.is_file() {
        return Err(Failure::Validation(messages::AUDIO_FILE_MISSING.into()));
    }
    let info = tools.probe(path)?;
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| s.len() < 12 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("audio");
    let original = store.put(path, extension)?;
    let waveform = tools.waveform(path, info.duration)?;
    let lease = store.lease("json")?;
    std::fs::write(
        lease.path(),
        serde_json::to_vec(&waveform).map_err(storage)?,
    )
    .map_err(storage)?;
    let waveform = store.put(lease.path(), "json")?;
    let id = MediaId::new();
    let recipe = MediaRecipe {
        id: RecipeId::new(),
        media: id,
        original: original.id,
        trim: TrimRange::new(MediaTime::ZERO, info.duration, info.duration)?,
        normalization: Normalization::Preserve,
        result: None,
        info: None,
        tool_version: tools.validate()?,
        part: None,
    };
    let media = MediaItem {
        id,
        title: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        author: String::new(),
        tags: vec![],
        original: original.id,
        info,
        provenance: Provenance::LocalFile {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
        },
        recipes: vec![recipe.id],
        icon: None,
        chapters: vec![],
    };
    Ok((media, original, recipe, waveform))
}
