fn main() {
    println!("cargo:rerun-if-env-changed=RUST4DELPHI_TEST_NATIVE");
    let directory = std::env::var("RUST4DELPHI_TEST_NATIVE")
        .expect("dependency regression fixture requires its native archive");
    println!("cargo:rerun-if-changed={directory}/fixture_native.lib");
    println!("cargo:rerun-if-changed={directory}/fixture_support.lib");
    println!("cargo:rustc-link-search=native={directory}");
    println!("cargo:rustc-link-lib=static=fixture_native");
    println!("cargo:rustc-link-lib=static:-bundle=fixture_support");
    println!("cargo:rustc-link-lib=ws2_32");
}
