//! Cherche les covers sur AniList : service gratuit, sans clé, pour un usage non commercial.
//!
//! Loba cherche seulement quand l'utilisateur le demande, et ne garde que la cover choisie.

use crate::{gemini::http, library::normal};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

#[derive(Clone)]
pub struct Found {
    pub title: String,
    /// Tous les noms connus de l'animé.
    names: Vec<String>,
    small: String,
    large: String,
}

pub fn search(name: &str) -> Result<Vec<Found>> {
    let url = std::env::var("LOBA_ANILIST_URL").unwrap_or_else(|_| "https://graphql.anilist.co".into());
    let body = json!({
        "query": "query ($name: String) { Page(perPage: 5) { media(search: $name, type: ANIME, isAdult: false, sort: SEARCH_MATCH) { \
                  title { romaji english native } synonyms startDate { year } coverImage { medium extraLarge } } } }",
        "variables": { "name": name },
    });
    let mut res = http(Duration::from_secs(20))
        .post(url)
        .send_json(&body)
        .context("AniList ne répond pas. Vérifiez Internet.")?;
    match res.status().as_u16() {
        200 => {}
        429 => bail!("AniList limite les recherches. Réessayez dans une minute."),
        n => bail!("AniList a refusé la recherche ({n})."),
    }
    let found = read(&res.body_mut().read_json()?);
    if found.is_empty() {
        bail!("AniList ne connaît pas ce nom. Essayez le titre japonais ou anglais.");
    }
    Ok(found)
}

fn read(reply: &Value) -> Vec<Found> {
    let list = reply["data"]["Page"]["media"].as_array().into_iter().flatten();
    list.filter_map(|m| {
        let title = m["title"]["romaji"].as_str().or(m["title"]["english"].as_str())?;
        let year = m["startDate"]["year"].as_u64().map(|y| format!(" ({y})")).unwrap_or_default();
        let large = m["coverImage"]["extraLarge"].as_str()?.to_string();
        let small = m["coverImage"]["medium"].as_str().map_or(large.clone(), Into::into);
        let names = ["romaji", "english", "native"].iter().filter_map(|k| m["title"][*k].as_str());
        let others = m["synonyms"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let names = names.chain(others).map(Into::into).collect();
        Some(Found { names, title: format!("{title}{year}"), small, large })
    })
    .collect()
}

/// Résultat assez sûr pour poser la cover sans demander. Une vidéo de vacances n'en a pas.
pub fn best(found: &[Found], name: &str) -> Option<usize> {
    let words = |s: &str| -> Vec<String> {
        let parts = s.split(|c: char| !c.is_alphanumeric());
        parts.map(normal).filter(|w| !w.is_empty()).collect()
    };
    let wanted = words(name);
    if wanted.is_empty() {
        return None;
    }
    let any = |test: &dyn Fn(&[String]) -> bool| {
        found.iter().position(|f| f.names.iter().map(|n| words(n)).any(|n| !n.is_empty() && test(&n)))
    };
    any(&|n| n == wanted)
        .or_else(|| any(&|n| n.starts_with(&wanted)))
        .or_else(|| any(&|n| n.concat().chars().count() >= 4 && wanted.starts_with(n)))
}

impl Found {
    pub fn save_small(&self, path: &Path) -> Result<()> {
        download(&self.small, path)
    }

    pub fn save_large(&self, path: &Path) -> Result<()> {
        download(&self.large, path)
    }
}

fn download(url: &str, path: &Path) -> Result<()> {
    let mut res = http(Duration::from_secs(30)).get(url).call().context("Image inaccessible")?;
    if res.status() != 200 {
        bail!("Image inaccessible ({}).", res.status());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, res.body_mut().with_config().limit(20 << 20).read_to_vec()?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_name_gives_a_cover() {
        let reply = json!({ "data": { "Page": { "media": [
            { "title": { "romaji": "Sousou no Frieren: Mini", "english": null }, "synonyms": [],
              "coverImage": { "extraLarge": "b" } },
            { "title": { "romaji": "Sousou no Frieren", "english": "Frieren: Beyond Journey’s End",
              "native": "葬送のフリーレン" }, "synonyms": ["Frieren : Après la fin du voyage"],
              "startDate": { "year": 2023 }, "coverImage": { "medium": "a", "extraLarge": "b" } },
        ] } } });
        let found = read(&reply);
        assert_eq!(found[1].title, "Sousou no Frieren (2023)");
        for name in ["Frieren", "sousou no frieren", "Frieren Apres la fin du voyage", "葬送のフリーレン"] {
            assert_eq!(best(&found, name), Some(1), "{name}");
        }
        assert_eq!(best(&found, "Vacances 2024"), None);
        assert_eq!(best(&found, "Sou"), None);
    }
}
