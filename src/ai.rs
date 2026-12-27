//! Choisit la clé pour chaque travail, et passe à la suivante quand un quota est fini.
//!
//! Les clés sont essayées dans l'ordre de l'écran des clés.

use crate::{
    config::{ApiKey, Config},
    gemini::{Gemini, http},
    listen::Word,
    providers::{Job, Kind},
    quota,
    task::Task,
    voices::Access,
    wav::Clip,
};
use anyhow::{Error, Result, anyhow};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    sync::Mutex,
    time::Duration,
};

/// Raison d'un échec. Elle décide de la suite : attendre, ou prendre une autre clé.
#[derive(Debug)]
pub enum Fail {
    /// Quota ou crédit fini : cette clé ne sert plus pour ce travail.
    Quota(Error),
    /// Clé refusée.
    Key(Error),
    /// La clé est bonne, mais ce modèle lui est fermé.
    Model(Error),
    /// Limite par minute, panne ou réseau : la même demande peut marcher plus tard.
    Wait(Duration, Error),
    /// Ce modèle ne peut pas faire cette demande.
    Unfit(Error),
    /// Il ne reste qu'un petit modèle : les autres clés passent avant.
    Weak,
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Fail::Quota(e) | Fail::Key(e) | Fail::Model(e) | Fail::Wait(_, e) | Fail::Unfit(e) => write!(f, "{e:#}"),
            Fail::Weak => f.write_str("Seul un petit modèle est ouvert à cette clé."),
        }
    }
}

impl Fail {
    pub fn error(self) -> Error {
        match self {
            Fail::Quota(e) | Fail::Key(e) | Fail::Model(e) | Fail::Wait(_, e) | Fail::Unfit(e) => e,
            Fail::Weak => anyhow!("{self}"),
        }
    }
}

/// Plus aucune clé ne peut faire ce travail pour le moment.
#[derive(Debug)]
pub struct Exhausted(String);

impl fmt::Display for Exhausted {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Exhausted {}

/// Résultat de la vérification d'une clé.
#[derive(Default)]
pub struct Checked {
    /// Adresse qui accepte la clé, si ce n'est pas la première.
    pub base: Option<String>,
    /// Ce que la clé ne permet pas.
    pub note: Option<String>,
    /// Voix de Mistral ouvertes à la clé, si la réponse est sûre.
    pub voices: Option<Access>,
}

pub struct Ai {
    config: Config,
    agent: ureq::Agent,
    /// Clés sans quota pendant ce travail. Chez Google, chaque modèle a son quota.
    /// Clés à ne plus essayer pour un travail, avec la raison.
    dead: Mutex<HashMap<(usize, Job), String>>,
    /// Modèles que l'abonnement d'une clé refuse.
    closed: Mutex<HashSet<(String, String)>>,
}

pub fn inline(mime: &str, data: &[u8]) -> Value {
    json!({ "inlineData": { "mimeType": mime, "data": BASE64_STANDARD.encode(data) } })
}

fn is_sound(part: &Value) -> bool {
    part["inlineData"]["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/"))
}

impl Ai {
    pub fn new(config: &Config) -> Self {
        Self { config: config.clone(), agent: http(Duration::from_secs(600)), dead: Mutex::default(), closed: Mutex::default() }
    }

    pub fn mistral_access(&self) -> Access {
        self.config.mistral_access()
    }

    pub fn has_voice(&self, kind: Kind) -> bool {
        match kind {
            Kind::Mistral => self.config.mistral_access() != Access::Closed,
            _ => self.config.has(kind),
        }
    }

    /// Demande une réponse JSON conforme à `schema`, écrit dans le style de Gemini.
    pub fn json(&self, parts: Vec<Value>, schema: Value, task: &Task) -> Result<Value> {
        let job = if parts.iter().any(|p| p["inlineData"]["mimeType"] == "image/jpeg") {
            Job::Images
        } else {
            Job::Text
        };
        let sound = parts.iter().any(is_sound);
        // Avec du son, les modèles qui entendent passent avant les autres.
        self.run(job, task, |k| k.can(job), |k| sound && !k.hears(), |key, last| match key.provider {
            Kind::Google => self.gemini(key).json(&parts, &schema),
            _ => self.chat(key, &parts, &schema, last),
        })
    }

    pub fn transcribe(&self, mp3: &[u8], task: &Task) -> Result<Vec<Word>> {
        self.run(Job::Listen, task, |k| k.can(Job::Listen), |_| false, |key, _| match key.provider {
            Kind::Google => self.gemini(key).transcribe(mp3),
            _ => self.voxtral_listen(key, mp3),
        })
    }

    pub fn speak_gemini(&self, text: &str, voice: &str, style: &str, task: &Task) -> Result<Clip> {
        self.run(Job::Voice, task, |k| k == Kind::Google, |_| false, |key, _| {
            self.gemini(key).speak(text, voice, style)
        })
    }

    pub fn speak_mistral(&self, text: &str, voice: &str, task: &Task) -> Result<Clip> {
        self.run(Job::Voice, task, |k| k == Kind::Mistral, |_| false, |key, _| self.voxtral_speak(key, text, voice))
    }

    fn voxtral_speak(&self, key: &ApiKey, text: &str, voice: &str) -> Result<Clip, Fail> {
        // Les voix de Marie existent aussi dans la version 2, ouverte à plus de comptes.
        let models = [self.config.mistral_tts_model.as_str(), "voxtral-mini-tts-2603"];
        let models = if voice.starts_with("fr_") { &models[..] } else { &models[..1] };
        let reply = self.first_open(key, models, |model| {
            self.post(key, "audio/speech", &json!({
                "model": model,
                "input": text,
                "voice_id": voice,
                "response_format": "wav",
            }))
        })?;
        BASE64_STANDARD
            .decode(reply["audio_data"].as_str().unwrap_or(""))
            .map_err(Error::from)
            .and_then(|bytes| Clip::parse(&bytes))
            .map_err(|e| Fail::Unfit(e.context("Mistral n'a pas renvoyé de son")))
    }

    /// Cherche quelles voix de Mistral la clé peut vraiment utiliser.
    pub fn mistral_voices(&self, key: &ApiKey) -> Result<Access, Fail> {
        for (voice, access) in [("voice_592", Access::All), ("fr_marie_neutral", Access::Marie)] {
            match self.voxtral_speak(key, "Bonjour.", voice) {
                Ok(_) => return Ok(access),
                Err(Fail::Model(_)) => {}
                Err(fail) => return Err(fail),
            }
        }
        Ok(Access::Closed)
    }

    /// Essaie les modèles dans l'ordre, et saute ceux que le compte ne peut pas utiliser.
    fn first_open(
        &self,
        key: &ApiKey,
        models: &[&str],
        ask: impl Fn(&str) -> Result<Value, Fail>,
    ) -> Result<Value, Fail> {
        for model in models {
            let id = (key.key.clone(), model.to_string());
            if self.closed.lock().unwrap().contains(&id) {
                continue;
            }
            match ask(model) {
                Err(Fail::Model(_)) => {
                    self.closed.lock().unwrap().insert(id);
                }
                other => return other,
            }
        }
        Err(Fail::Model(anyhow!("Ce compte n'a pas accès aux modèles nécessaires ({}).", models.join(", "))))
    }

    fn gemini(&self, key: &ApiKey) -> Gemini {
        Gemini::with_key(&self.config, &key.key)
    }

    /// Essaie les clés dans l'ordre. `last` place une clé à la fin de la file.
    /// `ask` reçoit vrai quand un petit modèle est accepté : aucune autre clé ne peut répondre.
    fn run<T>(
        &self,
        job: Job,
        task: &Task,
        can: impl Fn(Kind) -> bool,
        last: impl Fn(Kind) -> bool,
        ask: impl Fn(&ApiKey, bool) -> Result<T, Fail>,
    ) -> Result<T> {
        let mut keys: Vec<(usize, &ApiKey)> =
            self.config.keys.iter().enumerate().filter(|(_, k)| can(k.provider)).collect();
        keys.sort_by_key(|(_, k)| last(k.provider));
        if keys.is_empty() {
            let work = match job {
                Job::Text => "analyser le texte",
                Job::Images => "lire les images",
                Job::Listen => "écouter la vidéo. Ajoutez une clé Google ou Mistral",
                Job::Voice => "créer cette voix",
            };
            return Err(Exhausted(format!("Aucune clé ne peut {work}.")).into());
        }
        let mut reasons: Vec<Option<String>> = vec![None; self.config.keys.len()];
        let mut unfit = HashSet::new();
        for attempt in 0..5 {
            let mut pause: Option<Duration> = None;
            let mut queue: VecDeque<_> = keys.iter().map(|(i, key)| (*i, *key, false)).collect();
            while let Some((i, key, small)) = queue.pop_front() {
                task.check()?;
                if small && pause.is_some() && attempt < 4 {
                    // Une meilleure clé répondra bientôt.
                    continue;
                }
                if unfit.contains(&i) || self.dead.lock().unwrap().contains_key(&(i, job)) {
                    continue;
                }
                let fail = match ask(key, small) {
                    Ok(value) => {
                        quota::record(&key.key, job, quota::Event::Success);
                        return Ok(value);
                    }
                    Err(Fail::Weak) => {
                        queue.push_back((i, key, true));
                        continue;
                    }
                    Err(fail) => fail,
                };
                match &fail {
                    Fail::Quota(_) => quota::record(&key.key, job, quota::Event::Ended),
                    Fail::Key(_) => quota::record(&key.key, job, quota::Event::Refused),
                    _ => {}
                }
                let reason = format!("{} ({}) : {:#}", key.name, key.provider.label(), fail);
                match &fail {
                    Fail::Quota(_) | Fail::Key(_) | Fail::Model(_) => {
                        self.dead.lock().unwrap().insert((i, job), reason.clone());
                    }
                    Fail::Wait(time, _) => pause = Some(pause.map_or(*time, |p| p.min(*time))),
                    Fail::Unfit(_) => {
                        unfit.insert(i);
                    }
                    Fail::Weak => {}
                }
                eprintln!("{reason}");
                reasons[i] = Some(reason);
            }
            match pause {
                Some(time) if attempt < 4 => task.wait(time.min(Duration::from_secs(120)), "Limite de vitesse ou panne du service.")?,
                _ => break,
            }
        }
        let dead = self.dead.lock().unwrap();
        let why: Vec<String> =
            keys.iter().filter_map(|(i, _)| reasons[*i].clone().or(dead.get(&(*i, job)).cloned())).collect();
        let message = why.join("\n");
        // Une demande refusée ne se règle pas en attendant un quota.
        if unfit.is_empty() { Err(Exhausted(message).into()) } else { Err(anyhow!(message)) }
    }

    /// Envoie de petites demandes. Elles vérifient la clé, le modèle et le crédit.
    /// Une clé Mistral peut servir au texte, aux voix, ou aux deux.
    pub fn check_key(config: &Config, key: &ApiKey) -> Result<Checked> {
        let ai = Self::new(config);
        if key.provider == Kind::Google {
            ai.gemini(key).check_key().map_err(Fail::error)?;
            return Ok(Checked::default());
        }
        let mut text = Err(anyhow!("Clé refusée."));
        for (i, base) in key.provider.bases().iter().enumerate() {
            let key = ApiKey { base: (i > 0).then(|| base.to_string()), ..key.clone() };
            let reply = ai.ask_text(&key, true, |model| json!({
                "model": model,
                "messages": [{ "role": "user", "content": "Bonjour" }],
                "max_tokens": 16,
            }));
            match reply {
                Ok(_) => text = Ok(key.base),
                // Une autre région peut accepter la clé. La première raison est la plus utile.
                Err(Fail::Key(e)) if i == 0 => {
                    text = Err(e);
                    continue;
                }
                Err(Fail::Key(_)) => continue,
                Err(fail) => text = Err(fail.error()),
            }
            break;
        }
        if key.provider != Kind::Mistral {
            return Ok(Checked { base: text?, ..Checked::default() });
        }
        let voices = ai.mistral_voices(key);
        let mut notes = Vec::new();
        match (&text, &voices) {
            (Err(_), Err(_) | Ok(Access::Closed)) => return Err(text.unwrap_err()),
            (Err(e), _) => notes.push(format!("Texte impossible : {e:#}")),
            (Ok(_), _) if ai.closed.lock().unwrap().iter().any(|(_, m)| m == key.provider.models()[0]) => {
                notes.push("Texte : ce compte n'a pas accès au grand modèle. Un plus petit le remplace.".into());
            }
            _ => {}
        }
        match &voices {
            Ok(Access::Marie) => notes.push("Voix : Marie seulement, avec six humeurs.".into()),
            Ok(Access::Closed) => notes.push("Voix : aucune pour ce compte.".into()),
            Ok(Access::All) => {}
            Err(e) => notes.push(format!("Voix non vérifiées : {e}")),
        }
        Ok(Checked {
            base: None,
            note: (!notes.is_empty()).then(|| notes.join("\n")),
            voices: voices.ok(),
        })
    }

    /// Un modèle choisi à la main n'est jamais remplacé. Sans `small`, un petit modèle
    /// laisse d'abord la place aux autres clés.
    fn ask_text(&self, key: &ApiKey, small: bool, body: impl Fn(&str) -> Value) -> Result<Value, Fail> {
        let ask = |model: &str| {
            if model.starts_with("ministral") && !small {
                return Err(Fail::Weak);
            }
            self.post(key, "chat/completions", &body(model))
        };
        match &key.model {
            Some(model) => self.post(key, "chat/completions", &body(model)),
            None => self.first_open(key, key.provider.models(), ask),
        }
    }

    /// Format d'OpenAI, commun à tous les fournisseurs sauf Google.
    fn chat(&self, key: &ApiKey, parts: &[Value], schema: &Value, small: bool) -> Result<Value, Fail> {
        let sound = key.provider.hears() && parts.iter().any(is_sound);
        let reply = self.ask_text(key, small, |model| chat_body(key.provider, model, parts, schema, sound));
        let reply = match reply {
            // Un modèle choisi à la main n'entend pas toujours : on recommence sans le son.
            Err(Fail::Unfit(_)) if sound => {
                self.ask_text(key, small, |model| chat_body(key.provider, model, parts, schema, false))?
            }
            other => other?,
        };
        let choice = &reply["choices"][0];
        if matches!(choice["finish_reason"].as_str(), Some("length" | "model_context_window_exceeded")) {
            return Err(Fail::Unfit(anyhow!("La réponse est trop longue et a été coupée.")));
        }
        read_json(choice["message"]["content"].as_str().unwrap_or(""), schema).ok_or_else(|| {
            Fail::Unfit(anyhow!("Ce modèle a donné une réponse incomplète."))
        })
    }

    /// Transcription Voxtral : une étiquette de voix et une heure par phrase.
    fn voxtral_listen(&self, key: &ApiKey, mp3: &[u8]) -> Result<Vec<Word>, Fail> {
        let models = [self.config.mistral_transcribe_model.as_str(), "voxtral-mini-2602"];
        let reply = self.first_open(key, &models, |model| self.post_sound(key, model, mp3))?;
        Ok(reply["segments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let start = s["start"].as_f64()?;
                Some(Word {
                    start,
                    end: s["end"].as_f64().unwrap_or(start).max(start),
                    text: s["text"].as_str()?.trim().to_string(),
                    speaker: s["speaker_id"].as_str().unwrap_or("?").to_string(),
                })
            })
            .collect())
    }

    /// La langue est détectée : la version 2 refuse de la recevoir avec les heures.
    fn post_sound(&self, key: &ApiKey, model: &str, mp3: &[u8]) -> Result<Value, Fail> {
        const EDGE: &str = "loba-7f3a9c51e2d84b06";
        let mut body = Vec::with_capacity(mp3.len() + 1000);
        for (name, value) in [
            ("model", model),
            ("diarize", "true"),
            ("timestamp_granularities", "segment"),
        ] {
            body.extend(
                format!("--{EDGE}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                    .bytes(),
            );
        }
        body.extend(
            format!(
                "--{EDGE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"son.mp3\"\r\n\
                 Content-Type: audio/mpeg\r\n\r\n"
            )
            .bytes(),
        );
        body.extend(mp3);
        body.extend(format!("\r\n--{EDGE}--\r\n").bytes());
        let sent = self
            .agent
            .post(format!("{}/audio/transcriptions", key.base()))
            .header("Authorization", format!("Bearer {}", key.key))
            .content_type(format!("multipart/form-data; boundary={EDGE}"))
            .send(&body[..]);
        receive(sent)
    }

    fn post(&self, key: &ApiKey, path: &str, body: &Value) -> Result<Value, Fail> {
        receive(
            self.agent
                .post(format!("{}/{path}", key.base()))
                .header("Authorization", format!("Bearer {}", key.key))
                .send_json(body),
        )
    }
}

const NO_ALLOWANCE: &str = "La clé est bonne, mais ce compte Mistral ne donne pas accès à l'API. \
    Activez le paiement à l'usage ou un abonnement Pro sur admin.mistral.ai.";

fn receive(sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, Fail> {
    let network = |e: ureq::Error| {
        Fail::Wait(Duration::from_secs(5), anyhow!("Connexion impossible. Vérifiez Internet. ({e})"))
    };
    let mut res = sent.map_err(network)?;
    let status = res.status().as_u16();
    let retry = res
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok()?.parse::<f64>().ok())
        .map(|s| Duration::from_secs_f64(s.clamp(1.0, 120.0)));
    // Mistral donne sa limite par minute. Zéro : ce modèle est fermé au compte, attendre ne sert à rien.
    let limit = res
        .headers()
        .get("x-ratelimit-limit-req-minute")
        .and_then(|v| v.to_str().ok()?.trim().parse::<f64>().ok());
    let retry = retry.or(limit.filter(|n| *n > 0.0).map(|n| Duration::from_secs_f64((60.0 / n).clamp(5.0, 60.0) + 1.0)));
    let text = res.body_mut().with_config().limit(256 << 20).read_to_string().map_err(network)?;
    let reply: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status == 429 && limit == Some(0.0) {
        return Err(Fail::Model(anyhow!("Ce modèle est fermé à votre compte.")));
    }
    // OpenRouter peut répondre 200 avec une erreur dans le corps.
    let inner = reply["error"]["code"].as_u64().filter(|c| (400..600).contains(c));
    match (status, inner) {
        (200, None) if reply["error"].is_null() => Ok(reply),
        (200, code) => Err(explain(code.unwrap_or(500) as u16, &reply, &text, retry)),
        _ => Err(explain(status, &reply, &text, retry)),
    }
}

/// Traduit l'erreur d'un fournisseur en décision. Chacun a ses propres codes.
fn explain(status: u16, body: &Value, text: &str, retry: Option<Duration>) -> Fail {
    let short = |v: &Value| v.as_str().map(|m| m.chars().take(200).collect::<String>());
    let message = short(&body["error"]["message"])
        .or_else(|| short(&body["message"]))
        .unwrap_or_else(|| "sans détail".into());
    let code = match &body["error"]["code"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => match &body["code"] {
            Value::Number(n) => n.to_string(),
            other => other.as_str().unwrap_or("").to_string(),
        },
    };
    // Z.ai : 1113 est un solde vide, 1308 à 1321 sont des forfaits finis.
    let spent = matches!(code.parse::<u32>(), Ok(1113 | 1308..=1321))
        || ["insufficient_quota", "AllocationQuota", "Arrearage", "per-day", "nsufficient balance", "OUT_OF_SERVICE"]
            .iter()
            .any(|w| text.contains(w))
        || ["quota exceeded", "exceeded your quota", "monthly", "daily"]
            .iter()
            .any(|w| message.to_lowercase().contains(w));
    let in_flight = text.contains("openrouter_in_flight_budget");
    match status {
        402 if in_flight => {
            Fail::Wait(retry.unwrap_or(Duration::from_secs(20)), anyhow!("Trop de demandes en même temps."))
        }
        402 if code == "2314" => Fail::Quota(anyhow!(NO_ALLOWANCE)),
        402 => Fail::Quota(anyhow!("Il n'y a plus de crédit sur ce compte.")),
        400 | 403 | 429 if spent => Fail::Quota(anyhow!("Le quota est fini.")),
        401 => Fail::Key(anyhow!("Cette clé est refusée.")),
        403 if text.contains("tier_not_allowed") || code == "1910" => {
            Fail::Model(anyhow!("Votre abonnement ne donne pas accès à ce modèle."))
        }
        403 => Fail::Key(anyhow!("Cette clé n'a pas accès à ce modèle : {message}")),
        429 => Fail::Wait(
            retry.unwrap_or(Duration::from_secs(20)),
            anyhow!("Ce fournisseur limite les demandes pour le moment."),
        ),
        408 | 500.. => Fail::Wait(
            retry.unwrap_or(Duration::from_secs(8)),
            anyhow!("Ce service est en panne pour le moment ({status})."),
        ),
        _ => Fail::Unfit(anyhow!("Demande refusée ({status}) : {message}")),
    }
}

fn chat_body(kind: Kind, model: &str, parts: &[Value], schema: &Value, sound: bool) -> Value {
    let mut content = Vec::new();
    for part in parts {
        let (mime, data) = (part["inlineData"]["mimeType"].as_str(), &part["inlineData"]["data"]);
        content.push(match mime {
            Some(m) if m.starts_with("audio/") => {
                if !sound {
                    json!({ "type": "text", "text": "Le son n'est pas disponible : utilise seulement le texte." })
                } else {
                    json!({ "type": "input_audio", "input_audio": { "data": data, "format": "mp3" } })
                }
            }
            Some(m) => json!({ "type": "image_url", "image_url": {
                "url": format!("data:{m};base64,{}", data.as_str().unwrap_or(""))
            } }),
            None => json!({ "type": "text", "text": part["text"] }),
        });
    }
    let wrapped = wrap(schema);
    content.push(json!({ "type": "text", "text": format!(
        "Réponds seulement avec un objet JSON valide, sans texte autour, conforme à ce schéma :\n{wrapped}"
    ) }));
    let mut body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": content }],
    });
    match kind {
        Kind::DeepSeek => body["reasoning_effort"] = "low".into(),
        Kind::Qwen => body["enable_thinking"] = false.into(),
        Kind::Zai => {
            body["reasoning_effort"] = "low".into();
            body["max_tokens"] = 65_536.into();
        }
        _ => {}
    }
    // Les modèles d'images de Z.ai n'acceptent pas ce réglage.
    if kind != Kind::Zai {
        body["response_format"] = json!({ "type": "json_object" });
    }
    body
}

/// Schéma JSON standard. Une liste entre dans un objet, car ces API refusent une liste seule.
fn wrap(schema: &Value) -> Value {
    fn lower(v: &Value) -> Value {
        match v {
            Value::Object(o) => o
                .iter()
                .map(|(k, v)| match v {
                    Value::String(s) if k == "type" => (k.clone(), s.to_lowercase().into()),
                    _ => (k.clone(), lower(v)),
                })
                .collect::<serde_json::Map<_, _>>()
                .into(),
            Value::Array(a) => a.iter().map(lower).collect(),
            other => other.clone(),
        }
    }
    if schema["type"] == "ARRAY" {
        json!({ "type": "object", "properties": { "items": lower(schema) }, "required": ["items"] })
    } else {
        lower(schema)
    }
}

/// Lit la réponse et vérifie que les champs obligatoires sont là.
fn read_json(text: &str, schema: &Value) -> Option<Value> {
    let from = text.find('{')?;
    let to = text.rfind('}')?;
    let value: Value = serde_json::from_str(text.get(from..=to)?).ok()?;
    if schema["type"] == "ARRAY" {
        return value["items"].is_array().then(|| value["items"].clone());
    }
    let complete = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|k| k.as_str().is_some_and(|k| !value[k].is_null()));
    complete.then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn config(kinds: &[Kind]) -> Config {
        let mut c = Config::default();
        c.keys = kinds
            .iter()
            .enumerate()
            .map(|(i, k)| ApiKey { name: i.to_string(), provider: *k, key: "x".into(), ..Default::default() })
            .collect();
        c
    }

    fn quota() -> Fail {
        Fail::Quota(anyhow!("fini"))
    }

    #[test]
    fn every_key_is_used_before_giving_up() {
        // Sept clés du même fournisseur, puis un autre.
        let ai = Ai::new(&config(&[[Kind::Google; 7].as_slice(), &[Kind::Mistral]].concat()));
        let task = Task::new(|_, _| {});
        let asked = RefCell::new(Vec::new());
        let ask = |k: &ApiKey, _: bool| {
            asked.borrow_mut().push(k.name.clone());
            if k.provider == Kind::Google { Err(quota()) } else { Ok(1) }
        };
        assert_eq!(ai.run(Job::Text, &task, |_| true, |_| false, ask).unwrap(), 1);
        assert_eq!(asked.borrow().join(""), "01234567");
        // Les clés vides ne sont plus dérangées ensuite.
        asked.borrow_mut().clear();
        ai.run(Job::Text, &task, |_| true, |_| false, ask).unwrap();
        assert_eq!(asked.borrow().join(""), "7");
    }

    #[test]
    fn voices_never_change_provider_silently() {
        let ai = Ai::new(&config(&[Kind::Google, Kind::Mistral]));
        let task = Task::new(|_, _| {});
        let e = ai
            .run(Job::Voice, &task, |k| k == Kind::Google, |_| false, |_, _| Err::<(), _>(quota()))
            .unwrap_err();
        assert!(e.is::<Exhausted>());
    }

    #[test]
    fn a_small_model_answers_only_when_nothing_else_can() {
        let mut config = Config::default();
        config.add_key(Kind::Mistral, "petit", "a", "");
        config.add_key(Kind::Google, "grand", "b", "");
        let task = Task::new(|_, _| {});
        let ask = |google: bool| {
            Ai::new(&config).run(Job::Text, &task, |_| true, |_| false, |k, small| match k.provider {
                Kind::Google if google => Ok("grand"),
                Kind::Google => Err(Fail::Quota(anyhow!("fini"))),
                _ if small => Ok("petit"),
                _ => Err(Fail::Weak),
            })
        };
        assert_eq!(ask(true).unwrap(), "grand");
        assert_eq!(ask(false).unwrap(), "petit");
    }

    #[test]
    fn provider_errors_give_the_right_decision() {
        let decide = |status, body: &str| {
            explain(status, &serde_json::from_str(body).unwrap(), body, None)
        };
        assert!(matches!(decide(402, r#"{"error":{"message":"Insufficient Balance"}}"#), Fail::Quota(_)));
        assert!(matches!(decide(429, r#"{"error":{"code":"1113","message":"x"}}"#), Fail::Quota(_)));
        assert!(matches!(decide(429, r#"{"error":{"code":"1302","message":"x"}}"#), Fail::Wait(..)));
        assert!(matches!(decide(429, r#"{"error":{"code":"insufficient_quota"}}"#), Fail::Quota(_)));
        assert!(matches!(decide(429, r#"{"message":"Monthly quota exceeded"}"#), Fail::Quota(_)));
        assert!(matches!(decide(403, r#"{"error":{"code":"Arrearage"}}"#), Fail::Quota(_)));
        assert!(matches!(decide(403, r#"{"error":{"code":"AllocationQuota.FreeTierOnly"}}"#), Fail::Quota(_)));
        assert!(matches!(
            decide(429, r#"{"error":{"code":429,"message":"Rate limit exceeded: free-models-per-day"}}"#),
            Fail::Quota(_)
        ));
        assert!(matches!(
            decide(402, r#"{"error":{"metadata":{"limit_source":"openrouter_in_flight_budget"}}}"#),
            Fail::Wait(..)
        ));
        // Réponses vues chez Mistral le 26 décembre 2026.
        assert!(matches!(
            decide(403, r#"{"code":"1910","type":"tier_not_allowed","message":"x"}"#),
            Fail::Model(_)
        ));
        assert!(matches!(decide(429, r#"{"code":"1300","message":"Rate limit exceeded"}"#), Fail::Wait(..)));
        assert!(matches!(decide(402, r#"{"code":2314,"message":"x"}"#), Fail::Quota(_)));
        assert!(matches!(decide(401, "{}"), Fail::Key(_)));
        assert!(matches!(decide(400, r#"{"message":"bad"}"#), Fail::Unfit(_)));
        assert!(matches!(decide(503, "{}"), Fail::Wait(..)));
    }

    #[test]
    fn json_is_found_and_checked() {
        let list = json!({ "type": "ARRAY" });
        assert_eq!(read_json("```json\n{\"items\":[1]}\n```", &list), Some(json!([1])));
        let object = json!({ "type": "OBJECT", "required": ["a", "b"] });
        assert!(read_json(r#"{"a":1}"#, &object).is_none());
        assert!(read_json(r#"{"a":1,"b":[]}"#, &object).is_some());
        assert_eq!(wrap(&json!({"type": "ARRAY", "items": {"type": "STRING"}}))["properties"]["items"]["items"]["type"], "string");
    }
}
