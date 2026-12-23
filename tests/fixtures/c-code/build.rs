fn main() {
    for file in ["copies.h", "first.c", "second.c"] {
        println!("cargo:rerun-if-changed={file}");
    }
    cc::Build::new()
        .files(["first.c", "second.c"])
        .flag("/GS")
        .compile("c_code");
}
