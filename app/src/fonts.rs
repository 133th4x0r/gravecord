//! gg sans and gg mono, fetched at runtime from the official asset host with the pinned hashes, as
//! the official client loads them. Decoded fonts are cached on disk; nothing is bundled.

use anyhow::{Context, Result};
use dc_proto::pin;
use std::path::PathBuf;

/// `design/tokens/font-faces.json`, the faces required for the initial screen (`gg sans` and `gg mono`).
const CORE_FACES: [&str; 12] = [
    "66d715454104d24e", // gg sans 400
    "dd24010f3cf7def7", // gg sans 400 italic
    "b272b33815319bae", // gg sans 500
    "6a1346ad3821ff3c", // gg sans 500 italic
    "2df2c3ff74408972", // gg sans 600
    "d5d789aeb6282532", // gg sans 600 italic
    "189422196a4f8b53", // gg sans 700
    "ce3b8055f5114434", // gg sans 700 italic
    "b2fdbe507d6ce9ef", // gg sans 800
    "03dcf979852e8b8e", // gg sans 800 italic
    "249d0a057895c668", // gg mono 400
    "45efa6936fdfb918", // gg mono 700
];

/// Display faces used only on secondary surfaces (Nitro, Discover, Boost, Quests, Billing), registered after the
/// first frame so they never block startup.
const DEFERRED_FACES: [&str; 2] = [
    "404896f5b47121de", // ABC Ginto Discord Nord 700 italic (the Nitro page headings)
    "f83f3e7b5185847e", // ABC Ginto Discord Nord 700 upright (the Discover hero)
];

pub(crate) fn cache_dir() -> Result<PathBuf> {
    let dir = crate::storage::data_dir()
        .context("LOCALAPPDATA is not set")?
        .join("fonts");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

async fn face(client: &dc_http::Client, hash: &str) -> Result<Vec<u8>> {
    let cached = cache_dir()?.join(format!("{hash}.ttf"));
    if let Ok(bytes) = std::fs::read(&cached) {
        return Ok(bytes);
    }
    let url = format!("{}/assets/{hash}.woff2", pin::WEBAPP_ORIGIN);
    let compressed = client.fetch_public(&url).await?;
    let bytes = wuff::decompress_woff2(&compressed)
        .map_err(|error| anyhow::anyhow!("{hash}: {error:?}"))?;
    std::fs::write(&cached, &bytes)?;
    Ok(bytes)
}

fn load_cached_set(hashes: &[&str]) -> Option<Vec<Vec<u8>>> {
    let dir = crate::storage::data_dir()?.join("fonts");
    let mut faces = Vec::with_capacity(hashes.len());
    for hash in hashes {
        let bytes = std::fs::read(dir.join(format!("{hash}.ttf"))).ok()?;
        if bytes.is_empty() {
            return None;
        }
        faces.push(bytes);
    }
    Some(faces)
}

async fn load_set(client: &dc_http::Client, hashes: &[&str]) -> Result<Vec<Vec<u8>>> {
    let mut faces = Vec::with_capacity(hashes.len());
    for hash in hashes {
        faces.push(face(client, hash).await?);
    }
    Ok(faces)
}

pub fn load_cached() -> Option<Vec<Vec<u8>>> {
    let mut faces = load_cached_set(&CORE_FACES)?;
    faces.extend(load_cached_set(&DEFERRED_FACES)?);
    Some(faces)
}

pub fn load_cached_core() -> Option<Vec<Vec<u8>>> {
    load_cached_set(&CORE_FACES)
}

pub async fn load_core(client: &dc_http::Client) -> Result<Vec<Vec<u8>>> {
    load_set(client, &CORE_FACES).await
}

pub fn load_cached_deferred() -> Option<Vec<Vec<u8>>> {
    load_cached_set(&DEFERRED_FACES)
}

pub async fn load_deferred(client: &dc_http::Client) -> Result<Vec<Vec<u8>>> {
    load_set(client, &DEFERRED_FACES).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_and_deferred_faces_cover_all_unique_faces() {
        let mut seen = std::collections::HashSet::new();
        for hash in CORE_FACES.iter().chain(DEFERRED_FACES.iter()) {
            assert!(seen.insert(*hash), "duplicate face hash: {hash}");
        }
        assert_eq!(seen.len(), CORE_FACES.len() + DEFERRED_FACES.len());
        assert_eq!(seen.len(), 14);
    }
}
