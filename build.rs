use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=src/engine.rs");

    // The icon that Windows shows for the file.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "AniCookie")
        .set("FileDescription", "AniCookie")
        .compile()
        .expect("Could not add the icon");

    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let native = root.join("vcpkg_installed/x64-windows-nyaa");
    let lib = native.join("lib");
    assert!(
        lib.join("torrent-rasterbar.lib").exists(),
        "libtorrent is not built yet. Run setup.ps1 first."
    );

    cxx_build::bridge("src/engine.rs")
        .file("native/bridge.cpp")
        .include("native")
        .include(native.join("include"))
        .std("c++17")
        .flag("/EHsc")
        .flag("/bigobj")
        .flag("/utf-8")
        .define("_WIN32_WINNT", "0x0A00")
        .define("NOMINMAX", None)
        .define("WIN32_LEAN_AND_MEAN", None)
        .warnings(false)
        .compile("anicookie_bridge");

    println!("cargo:rustc-link-search=native={}", lib.display());
    // libtorrent first, then whatever it needs (OpenSSL, try_signal, Boost).
    println!("cargo:rustc-link-lib=static=torrent-rasterbar");
    for entry in std::fs::read_dir(&lib).unwrap().flatten() {
        let path = entry.path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if path.extension().is_some_and(|e| e == "lib") && name != "torrent-rasterbar" {
            println!("cargo:rustc-link-lib=static={name}");
        }
    }
    for system in [
        "advapi32", "bcrypt", "crypt32", "dbghelp", "iphlpapi", "mswsock", "ole32", "shell32", "user32", "ws2_32",
    ] {
        println!("cargo:rustc-link-lib={system}");
    }
}
