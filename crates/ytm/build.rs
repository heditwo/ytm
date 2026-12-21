//! Builds the icon into ytm.exe on Windows. Other platforms take the icon at run time.

fn main() {
    println!("cargo::rerun-if-changed=ytm.rc");
    println!("cargo::rerun-if-changed=../../assets/icon/ytm.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("ytm.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
