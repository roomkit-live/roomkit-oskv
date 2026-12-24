//! Gives the Windows executable its icon, version and manifest.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/oskv.ico");
        println!("cargo:rerun-if-changed=windows/oskv.manifest");
        winresource::WindowsResource::new()
            .set_icon("assets/oskv.ico")
            .set_manifest_file("windows/oskv.manifest")
            .set("ProductName", "OSKV")
            .set("FileDescription", "OSKV")
            .compile()
            .expect("Windows resources");
    }
}
