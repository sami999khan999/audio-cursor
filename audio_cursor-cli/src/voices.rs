//! The bundled list of Edge's neural voices.

use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct VoiceInfo {
    pub id: String,
    pub name: String,
    pub language: String,
    pub country: String,
    pub gender: String,
}

static ALL: LazyLock<Vec<VoiceInfo>> =
    LazyLock::new(|| serde_json::from_str(include_str!("voices.json")).expect("voices.json"));

pub fn all() -> &'static [VoiceInfo] {
    &ALL
}

/// What people call a country or its language, where the name doesn't hold the word.
const NICKNAMES: [(&str, &str); 9] = [
    ("british", "united kingdom"),
    ("uk", "united kingdom"),
    ("american", "united states"),
    ("us", "united states"),
    ("usa", "united states"),
    ("irish", "ireland"),
    ("canadian", "canada"),
    ("filipino", "philippines"),
    ("bengali", "bangla"),
];

/// Voices whose details hold every word of `query`.
pub fn search(query: &str) -> Vec<&'static VoiceInfo> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    all()
        .iter()
        .filter(|v| {
            let details = format!("{} {} {} {} {}", v.name, v.language, v.country, v.gender, v.id).to_lowercase();
            words.iter().all(|w| match w.as_str() {
                // "male" is inside "female"
                "male" => v.gender == "Male",
                w => {
                    let country = NICKNAMES.iter().find(|(nickname, _)| *nickname == w).map(|(_, c)| *c);
                    details.contains(country.unwrap_or(w))
                }
            })
        })
        .collect()
}

pub fn find(id: &str) -> Option<&'static VoiceInfo> {
    all().iter().find(|v| v.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_by_what_people_say() {
        let british = search("british female");
        assert!(british.iter().any(|v| v.name == "Sonia"));
        assert!(british.iter().all(|v| v.country == "United Kingdom" && v.gender == "Female"));
        assert!(search("english male").iter().all(|v| v.gender == "Male"));
        assert_eq!(search("").len(), all().len());
        assert!(find("en-US-JennyNeural").is_some());
    }
}
