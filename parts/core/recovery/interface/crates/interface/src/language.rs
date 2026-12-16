//! The language of the texts, selected from the locale the device was
//! installed with. The translations are part of the program.

use log::{debug, warn};

/// The translation for a locale such as fi_FI.UTF-8, by the directory of
/// its file. English, the language of the texts themselves, and a locale
/// without a translation give the empty name.
pub fn translation_of_locale(locale: &str) -> &'static str {
    let locale = locale.trim();
    let name = locale.strip_suffix(".UTF-8").unwrap_or(locale);
    match name {
        "fi_FI" => "fi",
        "sv_FI" | "sv_SE" => "sv",
        "de_DE" => "de",
        _ => "",
    }
}

/// Shows the texts in the language of a locale, or in English.
pub fn select_language_of(locale: Option<&str>) {
    let translation = translation_of_locale(locale.unwrap_or_default());
    debug!("the locale {locale:?} selects the translation {translation:?}");
    if let Err(error) = slint::select_bundled_translation(translation) {
        warn!("failed to select the translation {translation:?}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::Path;

    use polib::po_file;

    /// The languages of the translations, by the directory of their file.
    const TRANSLATIONS: [&str; 3] = ["fi", "sv", "de"];

    #[test]
    fn a_locale_selects_its_language_and_others_are_english() {
        assert_eq!(translation_of_locale("fi_FI.UTF-8"), "fi");
        assert_eq!(translation_of_locale("sv_FI.UTF-8\n"), "sv");
        assert_eq!(translation_of_locale("de_DE"), "de");
        assert_eq!(translation_of_locale("en_GB.UTF-8"), "");
        assert_eq!(translation_of_locale("xx"), "");
    }

    /// A translation that drops the place of a value, such as the name of
    /// a network, would show the text without it.
    #[test]
    fn every_translation_keeps_the_values_of_its_text() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
        for translation in TRANSLATIONS {
            let path = directory.join(format!(
                "translations/{translation}/LC_MESSAGES/recovery-interface.po"
            ));
            let catalog = po_file::parse(&path).unwrap();
            for message in catalog.messages() {
                let original = message.msgid();
                let translated = message.msgstr().unwrap();
                let values = original.matches("{}").count();
                assert_eq!(
                    translated.matches("{}").count(),
                    values,
                    "{original}"
                );
            }
        }
    }
}
