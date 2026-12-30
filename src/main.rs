#[cfg(feature = "gui")]
fn main() {
    if let Err(error) = spongenotes::app::run() {
        eprintln!("spongenotes: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(feature = "gui"))]
fn main() {
    eprintln!(
        "spongenotes was built without the GUI; rebuild with default features or --features gui"
    );
}
