//! Signalement d'un contenu fait par l'IA. Google le demande, sans quitter l'app.
//!
//! La clé est publique : elle permet seulement d'ajouter un signalement, pas de les lire.

use crate::gemini::http;
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::time::Duration;

const URL: &str = "https://lppagcszqwrkuydfqylg.supabase.co/rest/v1/loba_signalements";
const KEY: &str = "sb_publishable_8L0qdDQdSd7fM3CWf8kqJQ_4LR6i_Wk";
/// Limite de la table.
const LONGEST: usize = 2000;

/// `LOBA_REPORT_URL` permet de tester avec un faux serveur local.
pub fn send(reason: &str, message: &str) -> Result<()> {
    send_to(&std::env::var("LOBA_REPORT_URL").unwrap_or_else(|_| URL.into()), reason, message)
}

fn send_to(url: &str, reason: &str, message: &str) -> Result<()> {
    let message = message.trim();
    let length = message.chars().count();
    if length > LONGEST {
        bail!("Le message est trop long : {length} caractères, {LONGEST} au plus.");
    }
    let res = http(Duration::from_secs(20))
        .post(url)
        .header("apikey", KEY)
        .header("prefer", "return=minimal")
        .send_json(json!({ "motif": reason, "message": message, "version": env!("CARGO_PKG_VERSION") }))
        .context("Le signalement n'est pas parti. Vérifiez la connexion Internet, puis réessayez")?;
    match res.status().as_u16() {
        200..300 => Ok(()),
        code => bail!("Le signalement n'est pas parti (erreur {code}). Réessayez plus tard."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener};

    fn answer(status: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let seen = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let (mut request, mut buffer) = (String::new(), [0; 4096]);
            while !request.contains("\"version\"") || !request.ends_with('}') {
                let n = stream.read(&mut buffer).unwrap();
                assert!(n > 0, "demande coupée : {request}");
                request.push_str(&String::from_utf8_lossy(&buffer[..n]));
            }
            write!(stream, "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").unwrap();
            request
        });
        (url, seen)
    }

    #[test]
    fn a_report_is_sent_or_the_error_is_clear() {
        let (url, seen) = answer("201 Created");
        send_to(&url, "Autre", "  Voix choquante  ").unwrap();
        let request = seen.join().unwrap();
        let body: serde_json::Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body, json!({ "motif": "Autre", "message": "Voix choquante", "version": env!("CARGO_PKG_VERSION") }));

        let (url, _seen) = answer("403 Forbidden");
        assert!(send_to(&url, "Autre", "x").unwrap_err().to_string().contains("403"));
        assert!(send_to("http://127.0.0.1:9", "Autre", &"é".repeat(2001)).unwrap_err().to_string().contains("trop long"));
    }

    /// Envoie un vrai signalement d'essai. `cargo test vrai_signalement -- --ignored`
    #[test]
    #[ignore]
    fn vrai_signalement() {
        crate::use_ring();
        send("Autre", "Essai technique de Loba. À ignorer.").unwrap();
    }
}
