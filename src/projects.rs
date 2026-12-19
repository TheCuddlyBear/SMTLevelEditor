use crate::level::{
    CURRENT_FORMAT_VERSION, IssueSeverity, LevelDefinition, MAX_DIFFICULTY, MIN_DIFFICULTY,
    ValidationIssue, load_level_definition, validate_definition,
};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
use std::process::Command;

#[derive(Debug, Clone)]
pub struct ProjectEntry {
    pub folder_path: PathBuf,
    pub level_json_path: PathBuf,
    pub folder_name: String,
    pub definition: Option<LevelDefinition>,
    pub load_error: Option<String>,
    pub validation_issues: Vec<ValidationIssue>,
}

impl ProjectEntry {
    pub fn display_title(&self) -> &str {
        self.definition
            .as_ref()
            .map(|d| d.title.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.folder_name)
    }

    pub fn display_artist(&self) -> &str {
        self.definition
            .as_ref()
            .map(|d| d.artist.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Unknown Artist")
    }

    pub fn error_count(&self) -> usize {
        self.validation_issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Error)
            .count()
            + usize::from(self.load_error.is_some())
    }

    pub fn warning_count(&self) -> usize {
        self.validation_issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Warning)
            .count()
    }
}

fn resolve_documents_dir() -> PathBuf {
    dirs::document_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Documents")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn ensure_touchmusic_levels_dir(docs_dir: &Path) -> Result<PathBuf> {
    let dir = docs_dir.join("TouchMusic").join("levels");
    if !dir.is_dir() {
        fs::create_dir_all(&dir).with_context(|| {
            format!("Failed to create TouchMusic levels directory '{}'", dir.display())
        })?;
    }
    Ok(dir)
}

pub fn default_levels_dir() -> PathBuf {
    let docs = resolve_documents_dir();
    match ensure_touchmusic_levels_dir(&docs) {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("{err}");
            docs.join("TouchMusic").join("levels")
        }
    }
}

pub fn is_smtgame_source_dir(dir: &Path) -> bool {
    dir.join("project.godot").is_file()
        && dir.join("TouchMusic.csproj").is_file()
        && dir.join("scenes").join("levels").join("LevelLoader.cs").is_file()
        && dir.join("levels").is_dir()
}

pub fn detect_smtgame_levels_dir() -> Option<PathBuf> {
    let mut candidates = vec![resolve_documents_dir().join("SMTGame")];
    if let Ok(cwd) = std::env::current_dir()
        && let Some(parent) = cwd.parent()
    {
        let sibling = parent.join("SMTGame");
        if sibling != candidates[0] {
            candidates.push(sibling);
        }
    }

    candidates
        .into_iter()
        .find(|root| is_smtgame_source_dir(root))
        .map(|root| root.join("levels"))
}

pub fn find_level_file_in_dir(dir: &Path) -> Option<PathBuf> {
    let primary = dir.join("level.json");
    if primary.is_file() {
        return Some(primary);
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.ends_with(".level.json"))
                    .unwrap_or(false)
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

pub fn scan_projects(root: &Path) -> Vec<ProjectEntry> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };

    let mut projects = Vec::new();
    for entry in entries.flatten() {
        let folder_path = entry.path();
        if !folder_path.is_dir() {
            continue;
        }
        let Some(level_json_path) = find_level_file_in_dir(&folder_path) else {
            continue;
        };
        let folder_name = folder_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("level")
            .to_string();

        match load_level_definition(&level_json_path) {
            Ok(def) => {
                let validation_issues = validate_definition(&def, &folder_path);
                projects.push(ProjectEntry {
                    folder_path,
                    level_json_path,
                    folder_name,
                    definition: Some(def),
                    load_error: None,
                    validation_issues,
                });
            }
            Err(err) => {
                projects.push(ProjectEntry {
                    folder_path,
                    level_json_path,
                    folder_name,
                    definition: None,
                    load_error: Some(err.to_string()),
                    validation_issues: Vec::new(),
                });
            }
        }
    }

    projects.sort_by(|a, b| {
        a.display_title()
            .to_ascii_lowercase()
            .cmp(&b.display_title().to_ascii_lowercase())
            .then_with(|| a.folder_name.cmp(&b.folder_name))
    });
    projects
}

pub fn slugify_id(input: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in input.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "new-level".to_string()
    } else {
        out
    }
}

fn unique_folder_path(root: &Path, base_slug: &str) -> PathBuf {
    let clean = slugify_id(base_slug);
    let candidate = root.join(&clean);
    if !candidate.exists() {
        return candidate;
    }
    for n in 2..1000 {
        let next = root.join(format!("{clean}-{n}"));
        if !next.exists() {
            return next;
        }
    }
    root.join(format!("{clean}-{}", std::process::id()))
}

fn sanitize_audio_filename(source: &Path) -> String {
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .map(slugify_id)
        .unwrap_or_else(|| "song".to_string());
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| "ogg".to_string());
    format!("{stem}.{ext}")
}

pub fn create_project(
    root: &Path,
    title: &str,
    artist: &str,
    id: &str,
    bpm: i32,
    difficulty: Option<i32>,
    source_audio: Option<&Path>,
) -> Result<PathBuf> {
    fs::create_dir_all(root)
        .with_context(|| format!("Failed to create levels root '{}'", root.display()))?;

    let clean_title = if title.trim().is_empty() {
        "Untitled Song"
    } else {
        title.trim()
    };
    let clean_artist = if artist.trim().is_empty() {
        "Unknown Artist"
    } else {
        artist.trim()
    };
    let raw_id = if id.trim().is_empty() {
        slugify_id(clean_title)
    } else {
        slugify_id(id)
    };
    let folder = unique_folder_path(root, &raw_id);
    let final_id = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&raw_id)
        .to_string();

    fs::create_dir_all(&folder)
        .with_context(|| format!("Failed to create project folder '{}'", folder.display()))?;

    let audio_file = if let Some(src) = source_audio {
        if !src.is_file() {
            bail!("Selected audio file '{}' does not exist", src.display());
        }
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_else(|| "ogg".to_string());
        let dest_name = format!("song.{ext}");
        let dest = folder.join(&dest_name);
        fs::copy(src, &dest).with_context(|| {
            format!(
                "Failed to copy audio from '{}' to '{}'",
                src.display(),
                dest.display()
            )
        })?;
        dest_name
    } else {
        "song.ogg".to_string()
    };

    let def = LevelDefinition {
        format_version: CURRENT_FORMAT_VERSION,
        id: final_id,
        title: clean_title.to_string(),
        artist: clean_artist.to_string(),
        bpm: bpm.max(1),
        difficulty: difficulty.map(|d| d.clamp(MIN_DIFFICULTY, MAX_DIFFICULTY)),
        audio_file,
        audio_offset_ms: 0,
        notes: Vec::new(),
    };

    let level_path = folder.join("level.json");
    let json = serde_json::to_string_pretty(&def)?;
    fs::write(&level_path, format!("{json}\n"))
        .with_context(|| format!("Failed to write '{}'", level_path.display()))?;

    Ok(level_path)
}

pub fn duplicate_project(entry: &ProjectEntry, root: &Path) -> Result<PathBuf> {
    let base_id = entry
        .definition
        .as_ref()
        .map(|d| d.id.as_str())
        .unwrap_or(&entry.folder_name);
    let dest_folder = unique_folder_path(root, &format!("{base_id}-copy"));
    copy_dir_recursive(&entry.folder_path, &dest_folder)?;

    let new_id = dest_folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("copy")
        .to_string();

    let level_path = find_level_file_in_dir(&dest_folder)
        .unwrap_or_else(|| dest_folder.join("level.json"));

    if let Ok(mut def) = load_level_definition(&level_path) {
        def.id = new_id;
        def.title = format!("{} (Copy)", def.title.trim());
        let json = serde_json::to_string_pretty(&def)?;
        fs::write(&level_path, format!("{json}\n"))?;
    }

    Ok(level_path)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

pub fn delete_project(folder: &Path) -> Result<()> {
    if find_level_file_in_dir(folder).is_none() {
        bail!(
            "Refusing to delete '{}' because it does not contain a level file",
            folder.display()
        );
    }
    fs::remove_dir_all(folder)
        .with_context(|| format!("Failed to delete '{}'", folder.display()))?;
    Ok(())
}

pub fn replace_project_audio(level_dir: &Path, source_audio: &Path) -> Result<String> {
    if !source_audio.is_file() {
        bail!("Audio file '{}' does not exist", source_audio.display());
    }

    let canonical_dir = fs::canonicalize(level_dir).unwrap_or_else(|_| level_dir.to_path_buf());
    let canonical_src = fs::canonicalize(source_audio).unwrap_or_else(|_| source_audio.to_path_buf());

    if let Ok(rel) = canonical_src.strip_prefix(&canonical_dir) {
        let rel_str = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        if !rel_str.is_empty() {
            return Ok(rel_str);
        }
    }

    let dest_name = sanitize_audio_filename(source_audio);
    let dest = level_dir.join(&dest_name);
    fs::copy(source_audio, &dest).with_context(|| {
        format!(
            "Failed to copy audio '{}' into '{}'",
            source_audio.display(),
            dest.display()
        )
    })?;
    Ok(dest_name)
}

pub fn reveal_in_explorer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        if path.is_file() {
            let _ = Command::new("explorer.exe")
                .arg(format!("/select,{}", path.display()))
                .spawn();
        } else {
            let _ = Command::new("explorer.exe").arg(path).spawn();
        }
    }
    #[cfg(target_os = "linux")]
    {
        let target = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        let _ = Command::new("xdg-open").arg(target).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        if path.is_file() {
            let _ = Command::new("open").arg("-R").arg(path).spawn();
        } else {
            let _ = Command::new("open").arg(path).spawn();
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_crud_roundtrip() {
        let root = std::env::temp_dir().join("smt_projects_crud_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let src_audio = root.join("temp_audio.ogg");
        fs::write(&src_audio, b"ogg-bytes").unwrap();

        let projects_root = root.join("levels");
        let level_path = create_project(
            &projects_root,
            "My Cool Song!",
            "Test Artist",
            "",
            128,
            Some(4),
            Some(&src_audio),
        )
        .unwrap();

        assert!(level_path.exists());
        assert_eq!(level_path.file_name().unwrap(), "level.json");
        assert!(level_path.parent().unwrap().join("song.ogg").exists());

        let scanned = scan_projects(&projects_root);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].display_title(), "My Cool Song!");
        assert_eq!(scanned[0].error_count(), 0);
        let created_def = scanned[0].definition.as_ref().unwrap();
        assert_eq!(created_def.format_version, 3);
        assert_eq!(created_def.difficulty, Some(4));

        let dup_path = duplicate_project(&scanned[0], &projects_root).unwrap();
        assert!(dup_path.exists());
        let scanned2 = scan_projects(&projects_root);
        assert_eq!(scanned2.len(), 2);

        delete_project(dup_path.parent().unwrap()).unwrap();
        let scanned3 = scan_projects(&projects_root);
        assert_eq!(scanned3.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_touchmusic_levels_dir_creates_missing_dir() {
        let root = std::env::temp_dir().join("smt_ensure_touchmusic_test");
        let _ = fs::remove_dir_all(&root);

        let created = ensure_touchmusic_levels_dir(&root).unwrap();
        assert!(created.is_dir());
        assert_eq!(created, root.join("TouchMusic").join("levels"));

        // Calling again when already present succeeds idempotently.
        let again = ensure_touchmusic_levels_dir(&root).unwrap();
        assert_eq!(again, created);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn smtgame_source_detection_requires_source_files() {
        let root = std::env::temp_dir().join("smt_game_detect_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("levels")).unwrap();

        // Only having levels/ is not enough.
        assert!(!is_smtgame_source_dir(&root));

        fs::write(root.join("project.godot"), b"").unwrap();
        assert!(!is_smtgame_source_dir(&root));

        fs::write(root.join("TouchMusic.csproj"), b"").unwrap();
        assert!(!is_smtgame_source_dir(&root));

        let loader_dir = root.join("scenes").join("levels");
        fs::create_dir_all(&loader_dir).unwrap();
        fs::write(loader_dir.join("LevelLoader.cs"), b"").unwrap();
        assert!(is_smtgame_source_dir(&root));

        let _ = fs::remove_dir_all(&root);
    }
}
