use crate::paths;
use std::path::{Path, PathBuf};

pub const ATLAS_DIR_NAME: &str = ".atlas";
pub const ATLAS_DB_NAME: &str = "atlas.sqlite";
pub const ATLAS_APP_DIR_NAME: &str = "Atlas";
pub const AI_HISTORY_DIR_NAME: &str = "ai_history";

pub fn atlas_dir(space_root: &Path) -> Result<PathBuf, String> {
    paths::join_under(space_root, Path::new(ATLAS_DIR_NAME))
}

pub fn atlas_cache_dir(space_root: &Path) -> Result<PathBuf, String> {
    Ok(atlas_dir(space_root)?.join("cache"))
}

pub fn atlas_app_dir(space_root: &Path) -> Result<PathBuf, String> {
    let base = atlas_dir(space_root)?;
    paths::join_under(&base, Path::new(ATLAS_APP_DIR_NAME))
}

pub fn ai_history_dir(space_root: &Path) -> Result<PathBuf, String> {
    let base = atlas_app_dir(space_root)?;
    paths::join_under(&base, Path::new(AI_HISTORY_DIR_NAME))
}

pub fn ensure_atlas_dir(space_root: &Path) -> Result<PathBuf, String> {
    let dir = atlas_dir(space_root)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub fn ensure_atlas_cache_dir(space_root: &Path) -> Result<PathBuf, String> {
    let dir = atlas_cache_dir(space_root)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub fn ensure_atlas_app_dir(space_root: &Path) -> Result<PathBuf, String> {
    let dir = atlas_app_dir(space_root)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub fn ensure_ai_history_dir(space_root: &Path) -> Result<PathBuf, String> {
    let dir = ai_history_dir(space_root)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}
