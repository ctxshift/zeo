fn main() {
    const CLI_STACK_BYTES: usize = 8 * 1024 * 1024;
    let handle = std::thread::Builder::new()
        .name("zeo-cli".into())
        .stack_size(CLI_STACK_BYTES)
        .spawn(zeo::cli_main)
        .expect("failed to spawn zeo CLI thread");
    if let Err(payload) = handle.join() {
        std::panic::resume_unwind(payload);
    }
}
