use std::process::ExitCode;

const USAGE: &str =
    "usage: plq <command>\n\ncommands are added as the pipeline lands; see README.md";

fn main() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
