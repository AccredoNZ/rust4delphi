use super::*;

pub(super) fn matrix() {
    for arch in [Arch::Win32, Arch::Win64] {
        let root = repo().join("build/zlib-comparison").join(arch.name());
        fs::create_dir_all(root.join("source")).unwrap();
        let results = root.join("results");
        fs::create_dir_all(&results).unwrap();
        for (source, name) in [
            ("examples/zlib-rs/delphi/RustZlib.pas", "RustZlib.pas"),
            (
                "tests/zlib-rs/delphi/RustZlibCheck.pas",
                "RustZlibCheck.pas",
            ),
            ("tests/zlib-rs/delphi/RustZlibTest.dpr", "RustZlibTest.dpr"),
        ] {
            fs::copy(repo().join(source), root.join("source").join(name)).unwrap();
        }
        let generated = root.join("generated");
        build(
            Command::new(tool())
                .current_dir(repo())
                .args([
                    "build",
                    "examples/zlib-rs",
                    "--arch",
                    arch.name(),
                    "--delphi-project",
                ])
                .arg(root.join("source/RustZlibTest.dpr"))
                .arg("--build-root")
                .arg(&generated),
            &results,
            "build-zlib-comparison",
        );
        let output: serde_json::Value =
            serde_json::from_str(&read(&generated.join("results/application-output.json")))
                .unwrap();
        let exe = PathBuf::from(output["Application"].as_str().unwrap());
        let corpus = root.join("corpus");
        fs::create_dir_all(&corpus).unwrap();
        fs::write(
            corpus.join("hello.txt"),
            "Hello from Delphi and zlib-rs. ".repeat(40),
        )
        .unwrap();
        fs::write(corpus.join("bytes.bin"), (0..=255).collect::<Vec<u8>>()).unwrap();
        let text = child(
            Command::new(exe).arg(&corpus).current_dir(&root),
            &results,
            "compare-zlib",
            0,
        );
        contains(&text, &["RustZlibTest PASS"]);
        fs::write(results.join("PASS.txt"), "PASS Rust API, Rust C API and Delphi zlib round trips, identical bytes, damaged inputs and streaming parity\n").unwrap();
        cleanup_generated(&root);
    }
}
