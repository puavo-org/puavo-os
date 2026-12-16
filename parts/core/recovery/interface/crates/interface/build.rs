//! Compiles the interface and embeds its fonts and translations, so that
//! the program needs no font or translation files on the device.

use std::env;

const FONT_DIRECTORY: &str = "/usr/share/fonts/truetype/lato";
/// The gettext files of the languages other than English, by language.
const TRANSLATION_DIRECTORY: &str = "translations";

fn main() {
    let font_directory = env::var("RECOVERY_FONT_DIRECTORY")
        .unwrap_or_else(|_| FONT_DIRECTORY.to_string());
    println!("cargo:rerun-if-env-changed=RECOVERY_FONT_DIRECTORY");
    // Slint watches the interface files but not the translations.
    println!("cargo:rerun-if-changed={TRANSLATION_DIRECTORY}");

    let configuration = slint_build::CompilerConfiguration::new()
        .embed_resources(
            slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer,
        )
        .with_include_paths(vec![font_directory.into()])
        .with_bundled_translations(TRANSLATION_DIRECTORY);
    slint_build::compile_with_config("ui/recovery.slint", configuration)
        .expect("failed to compile the interface");
}
