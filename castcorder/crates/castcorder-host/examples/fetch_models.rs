//! `cargo run -p castcorder-host --example fetch_models -- DIR`: download the
//! speech models into DIR, as the app does by itself (CI, and
//! `task app:models`). Files already there are kept.

fn main() {
    let Some(dir) = std::env::args_os().nth(1) else {
        eprintln!("usage: fetch_models DIR");
        std::process::exit(2);
    };
    if let Err(e) = castcorder_host::speech::fetch_now(dir.as_ref(), &[]) {
        eprintln!("fetch_models: {e}");
        std::process::exit(1);
    }
    println!("MODELS_OK");
}
