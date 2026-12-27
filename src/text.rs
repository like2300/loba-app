//! Pages de texte : infos et conditions d'utilisation.

pub const ABOUT: &str = include_str!("../paquet/infos.txt");
/// Retiré de la version du Play Store, qui ne cherche pas de mise à jour.
pub const ABOUT_UPDATE: &str = ", et la recherche d'une nouvelle version au démarrage";
/// Le Play Store demande ce lien dans l'app.
pub const PRIVACY: &str = "https://like2300.github.io/loba-app/confidentialite.html";
pub const TERMS: &str = include_str!("../paquet/conditions.txt");

/// Une ligne « # » est un titre. Une ligne vide sépare deux paragraphes.
pub fn paragraphs(text: &str) -> Vec<(String, bool)> {
    text.split("\n\n")
        .flat_map(|block| {
            let (mut out, mut body) = (Vec::new(), Vec::new());
            for line in block.lines().map(str::trim).filter(|l| !l.is_empty()) {
                match line.strip_prefix("# ") {
                    Some(title) => out.push((title.to_string(), true)),
                    None => body.push(line),
                }
            }
            if !body.is_empty() {
                out.push((body.join(" "), false));
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn update_sentence_is_in_the_page() {
        assert!(super::ABOUT.contains(super::ABOUT_UPDATE));
    }

    #[test]
    fn titles_and_paragraphs() {
        let found = super::paragraphs("# Un\nligne a\nligne b\n\nfin\n\n# Deux\n");
        let shown: Vec<_> = found.iter().map(|(t, h)| (t.as_str(), *h)).collect();
        assert_eq!(shown, [("Un", true), ("ligne a ligne b", false), ("fin", false), ("Deux", true)]);
    }
}
