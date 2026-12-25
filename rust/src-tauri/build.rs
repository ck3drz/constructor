fn main() {
    println!("cargo:rerun-if-changed=../../static");
    println!("cargo:rerun-if-changed=../../templates");
    println!("cargo:rerun-if-changed=../../railway/arduino_libs");
    #[cfg(windows)]
    println!("cargo:rerun-if-changed=../target/debug/station-scheme.exe");
    #[cfg(windows)]
    println!("cargo:rerun-if-changed=../target/debug/station-scheme-mcp.exe");
    #[cfg(not(windows))]
    println!("cargo:rerun-if-changed=../target/debug/station-scheme");
    #[cfg(not(windows))]
    println!("cargo:rerun-if-changed=../target/debug/station-scheme-mcp");
    tauri_build::build()
}
