//! What Tauri needs built in: the icon, and the manifest on Windows.

fn main() {
    #[cfg(feature = "desktop")]
    tauri_build::build();
}
