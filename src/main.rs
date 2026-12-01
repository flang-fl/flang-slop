mod backend;
mod cli;
mod comptime;
mod dfir;
mod frontend;

fn main() -> std::process::ExitCode {
    cli::run()
}
