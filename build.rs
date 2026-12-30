use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(embed_telegram)");
    println!("cargo:rerun-if-env-changed=UVVY_EMBED_TELEGRAM");
    if env::var("UVVY_EMBED_TELEGRAM").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=embed_telegram");
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in [
        "chat-card",
        "header",
        "folders",
        "empty",
        "conversation",
        "composer",
        "message",
        "message-menu",
        "gallery",
        "accounts",
        "search",
        "search-hit",
    ] {
        let path = format!("ui/{name}.syna");
        println!("cargo:rerun-if-changed={path}");
        let source = fs::read_to_string(&path).unwrap();
        let document = syna_syntax::parse(&path, &source).unwrap_or_else(|e| panic!("{e}"));
        fs::write(
            output.join(format!("{name}.rs")),
            syna_syntax::generate_rust(&document),
        )
        .unwrap();
    }
}
