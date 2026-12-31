fn main() {
    // Installed beside guitar in target/release/, independently of the checkout path.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../../work/libtorch/lib");
    }
}
