// Ver src/cli.rs.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = app_lib::cli::run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
