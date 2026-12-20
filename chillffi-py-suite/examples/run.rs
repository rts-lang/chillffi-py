//!
//! Здесь ранер для всех примеров c Python;
//! Он использует основные общие механизмы для примеров и тестов из `src/lib.rs`.
//!
//!
//! Запуск:
//!
//! - `cargo ex <имя>`: Конкретный пример с его выводом;
//!
//! - `cargo exs`: Все примеры, кратко;
//!
//! - `cargo exv`: Все примеры, но с полным выводом из каждого.
//!
//!
//! Логика:
//!
//!   main() ⟶ Harness::prepare()   // Один раз: C-помощники, `venv`, модуль.
//!          ⟶ Harness::runAll()    // Примеры на питоне из `venv`.
//!          ⟶ Harness::runScript() // Один пример.
//!
// =================================================================================================
use chillffi_py_suite::{Harness, Labels, Output, VerboseFlag};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
// =================================================================================================

/// Флаг запуска всех примеров.
const AllFlag: &str = "--all";

/// Каталог с примерами: `examples/` этого крейта.
fn examplesDir() -> PathBuf
{
  PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples")
}

fn main() -> ExitCode
{
  // -----------------------------------------------------------------------------------------------
  // Режим запуска: `--all` — все примеры, иначе — один пример по имени.
  
  let args: Vec<String> = env::args().skip(1).collect();

  let all: bool = args.iter().any(|arg| arg == AllFlag);
  let verbose: bool = args.iter().any(|arg| arg == VerboseFlag);

  let harness: Harness = Harness::at(&examplesDir());

  if all {
    return harness.runAll(verbose, &Labels::Examples);
  }

  let Some(name) = args.first().filter(|name| !name.is_empty()) else
  {
    eprintln!("usage: `cargo ex <example-name>` | `cargo exs` | `cargo exv`");
    return ExitCode::from(2);
  };

  println!("example: {name}");

  // -----------------------------------------------------------------------------------------------
  // Подготовка окружения. Ошибка подготовки — пример не запустится.
  
  if let Err(error) = harness.prepare()
  {
    eprintln!("Setup failed: {error}");
    return ExitCode::FAILURE;
  }

  // -----------------------------------------------------------------------------------------------
  // Сам пример.
  
  let script: PathBuf = harness.scriptPath(name);

  if !script.exists()
  {
    eprintln!("No example `{name}`: {}", script.display());
    return ExitCode::FAILURE;
  }

  match harness.runScript(&script, Output::Stream)
  {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) =>
    {
      eprintln!("{error}");
      ExitCode::FAILURE
    }
  }
  
  // -----------------------------------------------------------------------------------------------
}

// =================================================================================================
