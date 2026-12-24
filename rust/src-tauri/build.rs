fn main() {
    println!("cargo:rerun-if-changed=../../static");
    println!("cargo:rerun-if-changed=../../templates");
    println!("cargo:rerun-if-changed=../../railway/arduino_libs");
    #[cfg(windows)]
    println!("cargo:rerun-if-changed=../target/debug/station-scheme.exe");
    #[cfg(not(windows))]
    println!("cargo:rerun-if-changed=../target/debug/station-scheme");
    tauri_build::build()
}
