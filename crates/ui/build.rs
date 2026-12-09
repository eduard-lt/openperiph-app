include!("../../packaging/windows/winres.rs");

fn main() {
    windows_resources("openperiph-ui", "OpenPeriph");
    // Embed images and fonts in the binary: the UI is one file next to the service.
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/main.slint", config).expect("Slint build failed");
}
