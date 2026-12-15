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
}
