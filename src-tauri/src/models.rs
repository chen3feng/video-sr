use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::model_registry;
use crate::paths::Paths;
use crate::types::{ManifestFile, ModelDownloadProgress, ModelManifest};

pub fn load_manifest(paths: &Paths) -> ModelManifest {
    let path = paths.manifest_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return ModelManifest::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn emit_progress(app: &AppHandle, id: &str, percent: f32, file: &str, downloaded: u64, total: u64) {
    let _ = app.emit(
        "model-download",
        ModelDownloadProgress {
            id: id.to_string(),
            percent,
            file: file.to_string(),
            downloaded,
            total,
        },
    );
}

fn file_already_present(dest: &Path, file: &ManifestFile) -> bool {
    if file.zip {
        let extracted = dest.with_extension("");
        return extracted.exists();
    }
    dest.exists()
}

fn download_file(
    client: &reqwest::blocking::Client,
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha: &str,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    if let Some(local_root) = url.strip_prefix("file://") {
        let src = PathBuf::from(local_root);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
        }
        std::fs::copy(&src, dest).map_err(|e| format!("copy {}: {e}", src.display()))?;
        // Local mirrors are a supported manifest source, so they must pass
        // the same integrity checks as HTTP downloads.
        if let Err(error) = verify_local_file(dest, expected_size, expected_sha) {
            let _ = std::fs::remove_file(dest);
            return Err(error);
        }
        on_progress(expected_size, expected_size);
        return Ok(());
    }

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    let part = dest.with_extension(format!(
        "{}.part",
        dest.extension().and_then(|e| e.to_str()).unwrap_or("bin")
    ));
    let _ = std::fs::remove_file(&part);

    let mut response = client
        .get(url)
        .send()
        .map_err(|e| format!("request {url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("HTTP {} for {url}", response.status()));
    }
    let content_length = response.content_length().unwrap_or(expected_size);
    let total = if expected_size > 0 {
        expected_size
    } else {
        content_length
    };

    let mut out = File::create(&part).map_err(|e| format!("create {}: {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    loop {
        let n = response
            .read(&mut buf)
            .map_err(|e| format!("read body: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("write {}: {e}", part.display()))?;
        hasher.update(&buf[..n]);
        downloaded += n as u64;
        if last_emit.elapsed() > Duration::from_millis(120) {
            on_progress(downloaded, total);
            last_emit = Instant::now();
        }
    }
    out.flush().map_err(|e| format!("flush: {e}"))?;
    drop(out);
    on_progress(downloaded, total);

    if expected_size > 0 && downloaded != expected_size {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "size mismatch for {}: expected {expected_size}, got {downloaded}",
            dest.display()
        ));
    }
    let actual = hex::encode(hasher.finalize());
    if !expected_sha.is_empty() && !actual.eq_ignore_ascii_case(expected_sha) {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "checksum mismatch for {}: expected {expected_sha}, got {actual}",
            dest.display()
        ));
    }
    std::fs::rename(&part, dest).map_err(|e| format!("rename {}: {e}", dest.display()))?;
    Ok(())
}

fn verify_local_file(path: &Path, expected_size: u64, expected_sha: &str) -> Result<(), String> {
    let actual_size = std::fs::metadata(path)
        .map(|m| m.len())
        .map_err(|e| format!("stat {}: {e}", path.display()))?;
    if expected_size > 0 && actual_size != expected_size {
        return Err(format!(
            "size mismatch for {}: expected {expected_size}, got {actual_size}",
            path.display()
        ));
    }
    if !expected_sha.is_empty() {
        let data = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let actual = hex::encode(Sha256::digest(&data));
        if !actual.eq_ignore_ascii_case(expected_sha) {
            return Err(format!(
                "checksum mismatch for {}: expected {expected_sha}, got {actual}",
                path.display()
            ));
        }
    }
    Ok(())
}

fn extract_zip(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("open zip: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("read zip: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("zip entry {i}: {e}"))?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest_dir.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| format!("mkdir: {e}"))?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
        let mut out =
            File::create(&out_path).map_err(|e| format!("create {}: {e}", out_path.display()))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("extract: {e}"))?;
    }
    Ok(())
}

/// Download every pack for `model_id` for the current platform.  Already
/// present files are skipped, so this doubles as a repair command.
pub fn download_model(app: &AppHandle, paths: &Paths, model_id: &str) -> Result<(), String> {
    let manifest = load_manifest(paths);
    if manifest.base_url.trim().is_empty() {
        return Err("model.noBaseUrl".into());
    }
    let Some(model) = manifest.models.iter().find(|m| m.id == model_id) else {
        return Err("model.notInManifest".into());
    };
    let platform = model_registry::platform_key();
    let Some(files) = model.files.get(platform) else {
        return Err("model.noPackForPlatform".into());
    };
    if files.is_empty() {
        return Err("model.emptyPack".into());
    }

    let root = paths.models_data.join(model_id);
    let pending: Vec<&ManifestFile> = files
        .iter()
        .filter(|f| {
            let dest = root.join(&f.path);
            !file_already_present(&dest, f)
        })
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let total_bytes: u64 = pending.iter().map(|f| f.size).sum();
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(60 * 60))
        .user_agent("VideoSR/0.1")
        .build()
        .map_err(|e| e.to_string())?;

    let mut base_done = 0u64;
    for file in &pending {
        let dest = root.join(&file.path);
        let url = format!(
            "{}/{}",
            manifest.base_url.trim_end_matches('/'),
            file.path.trim_start_matches('/')
        );
        let mut last_percent = -1i32;
        let mut on_progress = |downloaded: u64, total: u64| {
            let overall = base_done + downloaded;
            let denom = if total_bytes > 0 {
                total_bytes as f32
            } else if total > 0 {
                total as f32
            } else {
                0.0
            };
            let percent = if denom > 0.0 {
                (overall as f32 / denom * 100.0).min(99.0)
            } else {
                0.0
            };
            let rounded = percent as i32;
            if rounded != last_percent {
                last_percent = rounded;
                emit_progress(app, model_id, percent, &file.path, overall, total_bytes);
            }
        };

        let mut attempt = 0;
        loop {
            attempt += 1;
            match download_file(
                &client,
                &url,
                &dest,
                file.size,
                &file.sha256,
                &mut on_progress,
            ) {
                Ok(()) => break,
                Err(e) if attempt < 3 => {
                    let _ = app.emit(
                        "model-retry",
                        serde_json::json!({ "id": model_id, "file": file.path, "attempt": attempt, "error": e }),
                    );
                    std::thread::sleep(Duration::from_secs(2));
                }
                Err(e) => return Err(e),
            }
        }

        if file.zip {
            let dest_dir = dest.parent().unwrap_or(&root);
            extract_zip(&dest, dest_dir)?;
            let _ = std::fs::remove_file(&dest);
        }
        base_done += file.size.max(
            std::fs::metadata(&dest)
                .map(|m| m.len())
                .unwrap_or(file.size),
        );
    }

    emit_progress(app, model_id, 100.0, "", total_bytes, total_bytes);
    Ok(())
}

pub fn delete_model(paths: &Paths, model_id: &str) -> Result<(), String> {
    let data = paths.models_data.join(model_id);
    if data.exists() {
        std::fs::remove_dir_all(&data).map_err(|e| format!("remove model: {e}"))?;
        return Ok(());
    }
    let bundled = paths.models_resource.join(model_id);
    if bundled.exists() {
        return Err("model.bundled".into());
    }
    Err("model.notInstalled".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn manifest_file(path: &str, zip: bool) -> ManifestFile {
        ManifestFile {
            path: path.into(),
            size: 0,
            sha256: String::new(),
            zip,
        }
    }

    #[test]
    fn plain_files_are_present_when_the_destination_exists() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.bin");
        assert!(!file_already_present(
            &dest,
            &manifest_file("model.bin", false)
        ));
        fs::write(&dest, b"x").unwrap();
        assert!(file_already_present(
            &dest,
            &manifest_file("model.bin", false)
        ));
    }

    #[test]
    fn zip_packs_are_present_when_the_extracted_folder_exists() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.zip");
        assert!(!file_already_present(
            &dest,
            &manifest_file("pack.zip", true)
        ));
        fs::write(&dest, b"x").unwrap();
        assert!(!file_already_present(
            &dest,
            &manifest_file("pack.zip", true)
        ));
        fs::create_dir_all(dir.path().join("pack")).unwrap();
        assert!(file_already_present(
            &dest,
            &manifest_file("pack.zip", true)
        ));
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        for (name, data) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn extract_zip_creates_nested_files() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("pack.zip");
        write_zip(
            &zip_path,
            &[
                ("models/flownet.param", b"param"),
                ("models/flownet.bin", b"bin"),
            ],
        );
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        extract_zip(&zip_path, &out).unwrap();
        assert_eq!(
            fs::read(out.join("models").join("flownet.param")).unwrap(),
            b"param"
        );
        assert_eq!(
            fs::read(out.join("models").join("flownet.bin")).unwrap(),
            b"bin"
        );
    }

    #[test]
    fn extract_zip_skips_paths_that_escape_the_destination() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("evil.zip");
        let file = File::create(&zip_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        // A raw archive can contain traversal names; the writer may reject
        // them, so fall back to asserting the archive never contains them.
        if writer
            .start_file("../evil.txt", SimpleFileOptions::default())
            .is_ok()
        {
            writer.write_all(b"owned").unwrap();
        }
        let _ = writer.finish();

        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        extract_zip(&zip_path, &out).unwrap();
        assert!(!dir.path().join("evil.txt").exists());
        assert!(!dir.path().join("out").join("..").join("evil.txt").exists());
    }

    #[test]
    fn local_file_downloads_verify_size_and_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.bin");
        fs::write(&src, b"hello world").unwrap();
        let sha = hex::encode(Sha256::digest(b"hello world"));
        let dest = dir.path().join("dest.bin");
        let client = reqwest::blocking::Client::new();
        let mut calls = Vec::new();
        let url = format!("file://{}", src.display());
        download_file(&client, &url, &dest, 11, &sha, &mut |done, total| {
            calls.push((done, total));
        })
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"hello world");
        assert_eq!(calls, vec![(11, 11)]);
    }

    #[test]
    fn local_file_downloads_reject_a_checksum_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.bin");
        fs::write(&src, b"hello world").unwrap();
        let dest = dir.path().join("dest.bin");
        let client = reqwest::blocking::Client::new();
        let url = format!("file://{}", src.display());
        let error =
            download_file(&client, &url, &dest, 11, "deadbeef", &mut |_, _| {}).unwrap_err();
        assert!(error.contains("checksum mismatch"), "{error}");
    }

    #[test]
    fn local_file_downloads_reject_a_size_mismatch_and_remove_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.bin");
        fs::write(&src, b"hello world").unwrap();
        let dest = dir.path().join("dest.bin");
        let client = reqwest::blocking::Client::new();
        let url = format!("file://{}", src.display());
        let error = download_file(&client, &url, &dest, 99, "", &mut |_, _| {}).unwrap_err();
        assert!(error.contains("size mismatch"), "{error}");
        assert!(!dest.exists());
    }

    #[test]
    fn delete_model_prefers_downloaded_packs_and_protects_bundled_ones() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            resource_dir: dir.path().to_path_buf(),
            models_resource: dir.path().join("resources").join("models"),
            models_data: dir.path().join("data").join("models"),
            logs_dir: dir.path().join("logs"),
            temp_root: dir.path().join("temp"),
            ffmpeg: dir.path().join("ffmpeg"),
            ffprobe: dir.path().join("ffprobe"),
            realesrgan: dir.path().join("realesrgan"),
            rife: dir.path().join("rife"),
            coreml: None,
        };
        fs::create_dir_all(paths.models_data.join("downloaded")).unwrap();
        assert_eq!(delete_model(&paths, "downloaded"), Ok(()));
        assert!(!paths.models_data.join("downloaded").exists());

        fs::create_dir_all(paths.models_resource.join("bundled")).unwrap();
        assert_eq!(
            delete_model(&paths, "bundled"),
            Err("model.bundled".to_string())
        );
        assert_eq!(
            delete_model(&paths, "missing"),
            Err("model.notInstalled".to_string())
        );
    }

    #[test]
    fn manifest_json_parses_platform_packs() {
        let text = r#"{
            "version": 2,
            "baseUrl": "https://example.com/models",
            "models": [{
                "id": "realesr-animevideov3",
                "files": {
                    "macos-arm64": [
                        { "path": "anime.zip", "size": 12, "sha256": "abc", "zip": true }
                    ]
                }
            }]
        }"#;
        let manifest: ModelManifest = serde_json::from_str(text).unwrap();
        assert_eq!(manifest.version, 2);
        assert_eq!(manifest.base_url, "https://example.com/models");
        let files = manifest.models[0].files.get("macos-arm64").unwrap();
        assert_eq!(files[0].path, "anime.zip");
        assert!(files[0].zip);
        assert_eq!(files[0].size, 12);
    }
}
