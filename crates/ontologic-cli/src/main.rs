//! ontologic のコマンドライン。

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["--version"] {
        println!("ontologic {}", ontologic_core::version());
        return ExitCode::SUCCESS;
    }
    let result = std::env::current_dir()
        .map_err(Into::into)
        .and_then(|workspace| ontologic_core::run_issue_workflow(&workspace, &args));
    match result {
        Ok(output) => {
            if output.ends_with('\n') {
                print!("{output}");
            } else if !output.is_empty() {
                println!("{output}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ontologic: {error}");
            ExitCode::FAILURE
        }
    }
}
