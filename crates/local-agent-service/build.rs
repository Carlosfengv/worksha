fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = "src/task_memory/sentence.m";
        println!("cargo:rerun-if-changed={source}");
        let e5 = "src/task_memory/e5.m";
        println!("cargo:rerun-if-changed={e5}");
        let bge = "src/task_memory/bge.m";
        println!("cargo:rerun-if-changed={bge}");
        cc::Build::new()
            .file(bge)
            .file(e5)
            .file(source)
            .flag("-fobjc-arc")
            .compile("task_memory_sentence");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=NaturalLanguage");
        println!("cargo:rustc-link-lib=framework=CoreML");
    }
}
