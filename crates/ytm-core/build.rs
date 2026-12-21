//! libmpv: Linux links the system `libmpv.so`. Windows has no system copy, so point
//! `MPV_LIB_DIR` at a folder with `mpv.lib` (see the README).

fn main() {
    println!("cargo::rerun-if-env-changed=MPV_LIB_DIR");
    if let Some(dir) = std::env::var_os("MPV_LIB_DIR") {
        println!("cargo::rustc-link-search=native={}", std::path::Path::new(&dir).display());
    }
}
