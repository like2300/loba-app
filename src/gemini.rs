//! Client de l'API Gemini : texte structuré, images, son et voix.

use crate::{ai::{Fail, inline}, config::Config, listen::Word, providers::Kind, wav::Clip};
use anyhow::{Context, anyhow};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use std::time::Duration;

/// Sur Android, le vérificateur du système demande du code Kotlin : Loba utilise la liste de Mozilla.
#[cfg(target_os = "android")]
const ROOTS: ureq::tls::RootCerts = ureq::tls::RootCerts::WebPki;
#[cfg(not(target_os = "android"))]
const ROOTS: ureq::tls::RootCerts = ureq::tls::RootCerts::PlatformVerifier;

pub fn http(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ROOTS)
                .build(),
        )
        .build()
        .into()
}

pub struct Gemini {
    agent: ureq::Agent,
    base: String,
    key: String,
    text_model: String,
    tts_model: String,
    transcribe_model: String,
}

impl Gemini {
    pub fn with_key(config: &Config, key: &str) -> Self {
        Self {
            agent: http(Duration::from_secs(300)),
            base: crate::config::base(Kind::Google, None),
            key: key.to_string(),
            text_model: config.text_model.clone(),
            tts_model: config.tts_model.clone(),
            transcribe_model: config.transcribe_model.clone(),
        }
    }

    /// Lit la fiche d'un modèle : cela vérifie la clé sans utiliser le quota de voix.
    pub fn check_key(&self) -> Result<(), Fail> {
        for model in [&self.text_model, &self.tts_model] {
            let mut res = self
                .agent
                .get(format!("{}/models/{model}", self.base))
                .header("x-goog-api-key", &self.key)
                .call()
                .map_err(network)?;
            let status = res.status().as_u16();
            if status != 200 {
                let body = res.body_mut().read_json().unwrap_or(Value::Null);
                return Err(explain(status, &body, model));
            }
        }
        Ok(())
    }

    /// Demande une réponse JSON conforme à `schema`.
    pub fn json(&self, parts: &[Value], schema: &Value) -> Result<Value, Fail> {
        let body = json!({
            "contents": [{ "role": "user", "parts": parts }],
            "generationConfig": { "responseMimeType": "application/json", "responseSchema": schema },
        });
        let reply = self.call(&self.text_model, &body)?;
        let text: String = reply_parts(&reply)?
            .iter()
            .filter(|p| p["thought"] != true)
            .filter_map(|p| p["text"].as_str())
            .collect();
        serde_json::from_str(&text)
            .context("Gemini a donné une réponse incomplète. Réessayez.")
            .map_err(Fail::Unfit)
    }

    pub fn speak(&self, text: &str, voice: &str, style: &str) -> Result<Clip, Fail> {
        let mut part = json!({ "text": text });
        if !style.is_empty() {
            part["speechMetadata"] = json!({ "style": style });
        }
        let body = json!({
            "contents": [{ "role": "user", "parts": [part] }],
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {
                    "languageCode": "fr-FR",
                    "voiceConfig": { "prebuiltVoiceConfig": { "voiceName": voice } },
                },
            },
        });
        let reply = self.call(&self.tts_model, &body)?;
        let data = reply_parts(&reply)?
            .iter()
            .find(|p| p["inlineData"]["data"].is_string())
            .context("Gemini n'a pas renvoyé de son.")
            .map_err(Fail::Unfit)?;
        let bytes = BASE64_STANDARD
            .decode(data["inlineData"]["data"].as_str().unwrap_or(""))
            .map_err(|e| Fail::Unfit(e.into()))?;
        if bytes.starts_with(b"RIFF") {
            return Clip::parse(&bytes).map_err(Fail::Unfit);
        }
        // Les anciens modèles renvoient du PCM brut : « audio/L16;codec=pcm;rate=24000 ».
        let mime = data["inlineData"]["mimeType"].as_str().unwrap_or("");
        let rate = mime
            .split(';')
            .find_map(|p| p.trim().strip_prefix("rate="))
            .and_then(|r| r.parse().ok())
            .unwrap_or(24_000);
        Ok(Clip { rate, samples: crate::wav::pcm(&bytes, 1) })
    }

    /// Écrit ce qui est dit, avec l'heure de chaque mot et une étiquette par voix.
    pub fn transcribe(&self, mp3: &[u8]) -> Result<Vec<Word>, Fail> {
        let body = json!({
            "contents": [{ "role": "user", "parts": [inline("audio/mp3", mp3)] }],
            "generationConfig": {
                "audioTranscriptionConfig": {
                    "languageCodes": ["ja-JP"],
                    "mode": "VERBATIM",
                    "diarization": true,
                    "wordTimestamp": true,
                },
            },
        });
        let reply = self.call(&self.transcribe_model, &body)?;
        // Un passage sans parole donne une réponse sans contenu : ce n'est pas une erreur.
        let candidate = &reply["candidates"][0];
        if candidate["finishReason"] == "STOP" && candidate["content"]["parts"].is_null() {
            return Ok(Vec::new());
        }
        Ok(words(reply_parts(&reply)?))
    }

    /// Une seule demande. `Ai` décide ensuite d'attendre ou de changer de clé.
    fn call(&self, model: &str, body: &Value) -> Result<Value, Fail> {
        let url = format!("{}/models/{model}:generateContent", self.base);
        let mut res =
            self.agent.post(&url).header("x-goog-api-key", &self.key).send_json(body).map_err(network)?;
        let status = res.status().as_u16();
        let text = res.body_mut().with_config().limit(256 << 20).read_to_string().map_err(network)?;
        let reply = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status == 200 { Ok(reply) } else { Err(explain(status, &reply, model)) }
    }
}

fn reply_parts(reply: &Value) -> Result<&Vec<Value>, Fail> {
    let candidate = &reply["candidates"][0];
    let reason = candidate["finishReason"].as_str().unwrap_or("");
    if reason == "MAX_TOKENS" {
        return Err(Fail::Unfit(anyhow!("La réponse de Gemini est trop longue et a été coupée.")));
    }
    candidate["content"]["parts"].as_array().ok_or_else(|| {
        let block = reply["promptFeedback"]["blockReason"].as_str().unwrap_or(reason);
        Fail::Unfit(anyhow!("Gemini a refusé ce contenu ({block})."))
    })
}

fn words(parts: &[Value]) -> Vec<Word> {
    let seconds = |v: &Value| v.as_str()?.trim_end_matches('s').parse::<f64>().ok();
    let mut out: Vec<Word> = Vec::new();
    for part in parts {
        let heard = &part["audioTranscription"];
        for w in heard["words"].as_array().into_iter().flatten() {
            let Some(text) = w["word"].as_str() else { continue };
            // Google n'écrit pas toujours une valeur nulle : un début absent vaut zéro.
            let start = seconds(&w["startOffset"]).unwrap_or(0.0);
            out.push(Word {
                start,
                end: seconds(&w["endOffset"]).unwrap_or(start).max(start),
                text: text.to_string(),
                speaker: w["speakerLabel"]
                    .as_str()
                    .or(heard["speakerLabel"].as_str())
                    .unwrap_or("?")
                    .to_string(),
            });
        }
    }
    out
}

fn network(e: ureq::Error) -> Fail {
    Fail::Wait(Duration::from_secs(5), anyhow!("Connexion à Google impossible. Vérifiez Internet. ({e})"))
}

fn details<'a>(body: &'a Value, kind: &str) -> Option<&'a Value> {
    body["error"]["details"]
        .as_array()?
        .iter()
        .find(|d| d["@type"].as_str().is_some_and(|t| t.ends_with(kind)))
}

fn retry_delay(body: &Value) -> Option<f64> {
    details(body, "RetryInfo")?["retryDelay"].as_str()?.trim_end_matches('s').parse().ok()
}

fn daily_quota(body: &Value) -> bool {
    details(body, "QuotaFailure").is_some_and(|d| {
        d["violations"].as_array().is_some_and(|v| {
            v.iter().any(|q| q["quotaId"].as_str().is_some_and(|id| id.contains("PerDay")))
        })
    })
}

fn explain(status: u16, body: &Value, model: &str) -> Fail {
    let message = body["error"]["message"].as_str().unwrap_or("sans détail");
    let bad_key = details(body, "ErrorInfo").is_some_and(|d| d["reason"] == "API_KEY_INVALID")
        || message.contains("API key not valid");
    match status {
        _ if bad_key => Fail::Key(anyhow!("Google refuse cette clé.")),
        401 | 403 => Fail::Key(anyhow!("Cette clé n'a pas accès à Gemini : {message}")),
        404 => Fail::Unfit(anyhow!("Le modèle {model} n'existe plus ou n'est pas ouvert à cette clé.")),
        429 if daily_quota(body) => Fail::Quota(anyhow!("Le quota du jour est fini pour {model}.")),
        429 => Fail::Wait(
            Duration::from_secs_f64((retry_delay(body).unwrap_or(25.0) + 1.0).clamp(1.0, 120.0)),
            anyhow!("Google limite les demandes pour le moment."),
        ),
        500.. => Fail::Wait(
            Duration::from_secs(8),
            anyhow!("Le service de Google est en panne pour le moment ({status})."),
        ),
        _ => Fail::Unfit(anyhow!("Google a refusé la demande ({status}) : {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcription_spans_several_parts() {
        let parts = [
            json!({ "audioTranscription": { "speakerLabel": "spk_1", "words": [
                { "word": "はい", "endOffset": "0.400s" }] } }),
            json!({ "text": "x" }),
            json!({ "audioTranscription": { "speakerLabel": "spk_2", "words": [
                { "word": "え", "startOffset": "1.5s", "endOffset": "2s" }] } }),
        ];
        let w = words(&parts);
        assert_eq!((w[0].start, w[0].end, w[0].speaker.as_str()), (0.0, 0.4, "spk_1"));
        assert_eq!((w[1].start, w[1].end, w[1].speaker.as_str()), (1.5, 2.0, "spk_2"));
    }

    #[test]
    fn quota_errors() {
        let body = |id: &str| {
            json!({"error": {"message": "x", "details": [
                {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [{"quotaId": id}]},
                {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "12.5s"}
            ]}})
        };
        assert!(daily_quota(&body("GenerateRequestsPerDayPerProjectPerModel-FreeTier")));
        let minute = body("GenerateRequestsPerMinutePerProjectPerModel-FreeTier");
        assert!(!daily_quota(&minute));
        assert_eq!(retry_delay(&minute), Some(12.5));
    }
}
