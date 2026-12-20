//!
//! Здесь ранер для всех тестов с Python;
//! Он использует основные общие механизмы для примеров и тестов из `src/lib.rs`.
//!
//! 
//! Запуск:
//!
//! - `cargo test <test>`: Конкретный тест с его выводом.
//! 
//! - `cargo test`: Все тесты, кратко.
//!
//! - `cargo testv`: Все тесты, но с полным выводом из каждого.
//! 
//!
//! Логика:
//!
//!   main() ⟶ Harness::prepare()   // Один раз: C-помощники, `venv`, модуль.
//!          ⟶ Harness::runAll()    // Тесты на питоне из `venv`.
//!          ⟶ Harness::runScript() // Один тест.
//!
// =================================================================================================
use chillffi_py_suite::{Harness, Labels, Output, VerboseFlag};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
// =================================================================================================

/// Каталог с тестами: `tests/` этого крейта.
fn testsDir() -> PathBuf
{
  PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn main() -> ExitCode
{
  // -----------------------------------------------------------------------------------------------
  // Аргументы: `--verbose` (полный вывод) и, опционально, имя одного теста.

  let args: Vec<String> = env::args().skip(1).collect();

  let selected: Vec<&String> = args.iter().filter(|arg| !arg.starts_with("--")).collect();
  let verbose: bool = args.iter().any(|arg| arg == VerboseFlag);

  if selected.len() > 1
  {
    eprintln!("usage: `cargo test <test>`");
    return ExitCode::from(2);
  }

  let one: Option<String> = selected.first().map(|name| name.to_string());

  // Имя теста — только для `cargo test <test>`. У `cargo testv` (это
  // `--verbose`) имён нет: `testv` — это все тесты.
  if verbose && one.is_some()
  {
    eprintln!("usage: `cargo testv`");
    return ExitCode::from(2);
  }

  let harness: Harness = Harness::at(&testsDir());

  // Все тесты — прогон списком (`runAll`); имя теста — одиночный запуск
  // с полным выводом, как одиночный пример у раннера примеров.
  let Some(name) = one.as_ref() else {
    return harness.runAll(verbose, &Labels::Tests);
  };

  println!("test: {name}");

  // -----------------------------------------------------------------------------------------------
  // Подготовка окружения. Ошибка подготовки — тест не запустится.

  if let Err(error) = harness.prepare()
  {
    eprintln!("Setup failed: {error}");
    return ExitCode::FAILURE;
  }

  // -----------------------------------------------------------------------------------------------
  // Сам тест.

  let script: PathBuf = harness.scriptPath(name);

  if !script.exists()
  {
    eprintln!("No test `{name}`: {}", script.display());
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
