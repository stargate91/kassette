fn main() {
    println!("cargo:rerun-if-changed=../../packaging/windows/kassette.ico");

    #[cfg(windows)]
    {
        if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("../../packaging/windows/kassette.ico");
            res.compile()
                .expect("failed to compile Windows icon resource");
        }
    }
}

