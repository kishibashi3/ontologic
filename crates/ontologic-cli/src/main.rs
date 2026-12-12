//! ontologic のコマンドライン。

mod dashboard;
mod published_dashboard;
mod records;
mod standard_vocabulary;
mod web;

use std::error::Error;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

const STANDARD_VOCABULARY: &[u8] = include_bytes!("../../../vocab/ontologic-pm.ttl");

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["--no-open"] {
        let terminal = io::stdin().is_terminal();
        return match start_dashboard(
            terminal,
            standard_vocabulary::initialize,
            &mut io::stderr(),
            || web::serve(args.is_empty()),
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ontologic: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let Some((command, rest)) = args.split_first()
        && command == "review"
    {
        return match web::serve_review(rest) {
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
    if let Some((command, rest)) = args.split_first()
        && matches!(command.as_str(), "record" | "view")
    {
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .map_err(Into::into)
            .and_then(|runtime| {
                if command == "view" {
                    runtime.block_on(published_dashboard::run(rest))
                } else {
                    runtime.block_on(records::run(rest))
                }
            });
        return match result {
            Ok((output, complete)) => {
                println!("{output}");
                if complete {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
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

fn start_dashboard(
    terminal: bool,
    initialize: impl FnOnce() -> Result<(), Box<dyn Error>>,
    diagnostics: &mut impl Write,
    serve: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if terminal {
        if let Err(error) = initialize() {
            let _ = writeln!(
                diagnostics,
                "標準語彙の初回投入に失敗しました。ダッシュボードを起動します。({error})"
            );
        }
    } else {
        let _ = writeln!(
            diagnostics,
            "標準入力が端末に接続されていないため、標準語彙の初回投入を省略します。投入するには案件のディレクトリで端末から ontologic を起動してください。"
        );
    }
    serve()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_starts_and_reports_vocabulary_failure() -> Result<(), Box<dyn Error>> {
        let mut diagnostics = Vec::new();
        let mut started = false;
        start_dashboard(
            true,
            || Err("保存先を開けません".into()),
            &mut diagnostics,
            || {
                started = true;
                Ok(())
            },
        )?;
        assert!(started);
        let message = String::from_utf8(diagnostics)?;
        assert!(message.contains("標準語彙の初回投入に失敗しました"));
        assert!(message.contains("保存先を開けません"));
        Ok(())
    }

    #[test]
    fn dashboard_without_terminal_explains_how_to_install_vocabulary() -> Result<(), Box<dyn Error>>
    {
        let mut diagnostics = Vec::new();
        let mut started = false;
        start_dashboard(
            false,
            || panic!("端末なしで初回投入を試みました"),
            &mut diagnostics,
            || {
                started = true;
                Ok(())
            },
        )?;
        assert!(started);
        let message = String::from_utf8(diagnostics)?;
        assert!(message.contains("標準入力が端末に接続されていない"));
        assert!(message.contains("端末から ontologic を起動してください"));
        Ok(())
    }
}
