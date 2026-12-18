fn main() {
    let is_debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let config = slint_build::CompilerConfiguration::new().with_debug_info(is_debug);
            slint_build::compile_with_config("ui/app_window.slint", config)
                .expect("Error al compilar la interfaz de Slint");
        })
        .unwrap()
        .join()
        .unwrap();

    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.compile()
            .expect("Failed to compile Windows icon resource");
    }
}
