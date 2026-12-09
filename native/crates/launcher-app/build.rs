fn main() {
    println!("cargo:rerun-if-changed=cmlauncher.rc");
    println!("cargo:rerun-if-changed=assets/cmlauncher.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("cmlauncher.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the CMLauncher Windows icon");
    }
}
