use std::process::Command;

#[test]
fn native_controls_render_without_showing_windows() {
    let status = Command::new(env!("CARGO_BIN_EXE_GuitarWorkshop"))
        .arg("--smoke-test")
        .env_remove("GW_SMOKE_DIR")
        .status()
        .unwrap();
    assert!(status.success());
}
