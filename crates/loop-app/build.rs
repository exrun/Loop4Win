//! Build script: embeds the Loop brand icon (`assets/icon.ico`, via `app.rc`)
//! as `Loop4Win.exe`'s Win32 icon resource so Explorer, the taskbar and
//! Alt+Tab show the app mark instead of the generic executable icon.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    let result = embed_resource::compile("app.rc", embed_resource::NONE).manifest_required();
    if let Err(error) = result {
        panic!("failed to embed app.rc icon resource: {error}");
    }
}
