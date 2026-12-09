//! Gives the Windows program its icon. The icon file is drawn by
//! `cargo xtask icon`.

fn main() {
    let icon = "../../assets/icon/beacon.ico";
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(icon);
        if let Err(e) = resource.compile() {
            // The program works without its icon; say why it is missing.
            println!("cargo:warning=the program icon was not embedded: {e}");
        }
    }
}
