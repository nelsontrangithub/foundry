/// GPUI resolves this family to the platform system UI font.
pub const UI: &str = ".SystemUIFont";
pub const FIXED_FONT: &str = "Menlo";
/// Code, keyboard hints and numeric readouts in the chat and chrome. The
/// terminal and code editor keep `FIXED_FONT`. Bundled; see `load`.
pub const MONO: &str = "Obel Mono";

/// Static faces: GPUI selects named faces and does not instantiate variable
/// weight axes, so each weight the app draws ships as its own file.
const MONO_FACES: &[&[u8]] = &[
    include_bytes!("../assets/fonts/obel-mono/ObelMono-Regular.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-Italic.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-Medium.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-MediumItalic.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-SemiBold.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-SemiBoldItalic.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-Bold.otf"),
    include_bytes!("../assets/fonts/obel-mono/ObelMono-BoldItalic.otf"),
];

/// Registers the bundled faces with GPUI's text system.
pub(crate) fn load(cx: &mut gpui::App) {
    let faces = MONO_FACES
        .iter()
        .map(|bytes| std::borrow::Cow::Borrowed(*bytes))
        .collect();
    if let Err(error) = cx.text_system().add_fonts(faces) {
        eprintln!("Could not load the bundled {MONO} font: {error}");
    }
}
