fn main() {
    if std::env::args().any(|arg| arg == "--version") {
        println!("zeo-lsp {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(error) = zeo::lsp::run() {
        eprintln!("zeo-lsp: {error}");
        std::process::exit(1);
    }
}
