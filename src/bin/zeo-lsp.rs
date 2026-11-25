fn main() {
    if std::env::args().any(|arg| arg == "--version") {
        println!("zeo-lsp {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if std::env::args().any(|arg| arg == "--build-info") {
        println!("zeo-lsp {}", env!("CARGO_PKG_VERSION"));
        println!("manifest parser: {}", zeo::manifest_parser_id());
        println!(
            "language surface: {}",
            zeo::editor_surface::language_surface_id()
        );
        match std::env::current_exe() {
            Ok(path) => println!("executable: {}", path.display()),
            Err(error) => {
                eprintln!("zeo-lsp: cannot locate executable: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Err(error) = zeo::lsp::run() {
        eprintln!("zeo-lsp: {error}");
        std::process::exit(1);
    }
}
