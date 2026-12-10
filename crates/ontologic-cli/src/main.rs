//! ontologic のコマンドライン。

mod standard_vocabulary;
mod web;

use std::io::{self, Write};
use std::process::ExitCode;

const STANDARD_VOCABULARY: &[u8] = include_bytes!("../../../vocab/ontologic-pm.ttl");

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["--no-open"] {
        return match standard_vocabulary::initialize()
            .and_then(|()| web::serve(args.is_empty()).map_err(Into::into))
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ontologic: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args == ["--version"] {
        println!("ontologic {}", ontologic_core::version());
        return ExitCode::SUCCESS;
    }
    if args == ["--print-standard-vocabulary"] {
        return match io::stdout().lock().write_all(STANDARD_VOCABULARY) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ontologic: {error}");
                ExitCode::FAILURE
            }
        };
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
