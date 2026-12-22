//! Linux links system `libmpv.so`; Windows needs `MPV_LIB_DIR` with `mpv.lib` (see README).

fn main() {
    println!("cargo::rerun-if-env-changed=MPV_LIB_DIR");
    if let Some(dir) = std::env::var_os("MPV_LIB_DIR") {
        println!("cargo::rustc-link-search=native={}", std::path::Path::new(&dir).display());
    }
}
