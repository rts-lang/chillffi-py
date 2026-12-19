//!
//! Здесь ранер для всех тестов.
//!
//! Тесты — это `tests/<имя>/main.py` (рядом могут лежать C-помощники).
//! 
//! Таргет объявлен с `harness = false`: это обычная программа со своим `main`,
//! а код возврата (упавший тест -> `ExitCode::FAILURE`) становится результатом `cargo test`.
//!
//!
//! Запуск:
//!
//! - `cargo test`: Все тесты, кратко.
//!
//! - `cargo testv`: Все тесты, но с полным выводом каждого.
//!
//! - `cargo test <test>`: Конкретный тест с его выводом.
//!
//! Аргументы после `--` cargo отдаёт самому сьюту (`harness = false` — это
//! обычная программа со своим `main`), поэтому режим вывода выбирается здесь.
//!
//!
//! Логика:
//!
//!   main() -> Harness::prepare()   // Один раз: C-помощники, venv, модуль
//!          -> Harness::runAll()    // Тесты на питоне из venv
//!          -> Harness::runScript() // Один тест
//!
//!
//! Сам механизм — подготовка окружения, запуск скриптов, слова в выводе —
//! общий для примеров и тестов и живёт в `src/lib.rs` этого крейта;
//! почему так — рассказано там же.
//! 
//! Здесь только контракт аргументов тестов (`--verbose`, имя) и слово `test`.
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
    eprintln!("usage: cargo test <test>");
    return ExitCode::from(2);
  }

  let one: Option<String> = selected.first().map(|name| name.to_string());

  // Имя теста — только для `cargo test <test>`. У `cargo testv` (это
  // `--verbose`) имён нет: `testv` — это все тесты.
  if verbose && one.is_some()
  {
    eprintln!("usage: cargo testv");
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
    eprintln!("No test '{name}': {}", script.display());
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
