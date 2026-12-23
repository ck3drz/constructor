fn main() {
    println!("cargo:rerun-if-changed=../../static");
    println!("cargo:rerun-if-changed=../../templates");
    println!("cargo:rerun-if-changed=../../railway/arduino_libs");
    println!("cargo:rerun-if-changed=../target/debug/station-scheme.exe");
    tauri_build::build()
}
