fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("compile the interface");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rerun-if-changed=ui/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("ui/icon.ico")
            .compile()
            .expect("add the program icon");
    }
}
