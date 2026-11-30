fn main() {
    println!("cargo:rerun-if-changed=catapult.rc");
    println!("cargo:rerun-if-changed=assets/catapult.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("catapult.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the Catapult Windows icon");
    }
}
