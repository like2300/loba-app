//! Fournisseurs d'IA : adresses, modèles par défaut et travaux possibles.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Google,
    Mistral,
    OpenRouter,
    DeepSeek,
    Qwen,
    Zai,
}

/// Un travail demandé à un fournisseur.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Job {
    /// Texte, avec ou sans le son de la vidéo.
    Text,
    /// Lecture des sous-titres incrustés.
    Images,
    /// Japonais écrit avec l'heure et l'étiquette de chaque voix.
    Listen,
    Voice,
}

impl Kind {
    pub const ALL: [Kind; 6] =
        [Kind::Google, Kind::Mistral, Kind::OpenRouter, Kind::DeepSeek, Kind::Qwen, Kind::Zai];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Google => "Google Gemini",
            Kind::Mistral => "Mistral",
            Kind::OpenRouter => "OpenRouter",
            Kind::DeepSeek => "DeepSeek",
            Kind::Qwen => "Qwen (Alibaba)",
            Kind::Zai => "Z.ai (GLM)",
        }
    }

    /// Page où l'on crée une clé.
    pub fn site(self) -> &'static str {
        match self {
            Kind::Google => "https://aistudio.google.com/apikey",
            Kind::Mistral => "https://console.mistral.ai/api-keys",
            Kind::OpenRouter => "https://openrouter.ai/settings/keys",
            Kind::DeepSeek => "https://platform.deepseek.com/api_keys",
            Kind::Qwen => "https://modelstudio.console.alibabacloud.com/",
            Kind::Zai => "https://z.ai/manage-apikey/apikey-list",
        }
    }

    pub fn can(self, job: Job) -> bool {
        match job {
            Job::Text | Job::Images => true,
            Job::Listen | Job::Voice => matches!(self, Kind::Google | Kind::Mistral),
        }
    }

    /// Le modèle de texte peut aussi écouter la vidéo pour reconnaître les personnages.
    pub fn hears(self) -> bool {
        matches!(self, Kind::Google | Kind::OpenRouter)
    }

    pub fn roles(self) -> &'static str {
        match self {
            Kind::Google => "Texte, images, son, écoute, voix",
            Kind::Mistral => "Texte, images, écoute, voix",
            Kind::OpenRouter => "Texte, images, son",
            Kind::DeepSeek | Kind::Qwen | Kind::Zai => "Texte, images",
        }
    }

    /// Modèles de texte et d'images, du meilleur au plus accessible. Celui de Google vient des réglages.
    pub fn models(self) -> &'static [&'static str] {
        match self {
            Kind::Google => &[],
            Kind::Mistral => &["mistral-large-4-0", "mistral-small-latest", "ministral-8b-latest"],
            Kind::OpenRouter => &["~google/gemini-flash-latest"],
            Kind::DeepSeek => &["deepseek-flash"],
            Kind::Qwen => &["qwen3.7-plus"],
            Kind::Zai => &["glm-5.3-flash"],
        }
    }

    /// Adresses possibles. Chez Alibaba, une clé marche dans une seule région.
    pub fn bases(self) -> &'static [&'static str] {
        match self {
            Kind::Google => &["https://generativelanguage.googleapis.com/v1beta"],
            Kind::Mistral => &["https://api.mistral.ai/v1"],
            Kind::OpenRouter => &["https://openrouter.ai/api/v1"],
            Kind::DeepSeek => &["https://api.deepseek.com"],
            Kind::Qwen => &[
                "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
                "https://dashscope.aliyuncs.com/compatible-mode/v1",
                "https://dashscope-us.aliyuncs.com/compatible-mode/v1",
            ],
            Kind::Zai => &["https://api.z.ai/api/paas/v4"],
        }
    }
}
