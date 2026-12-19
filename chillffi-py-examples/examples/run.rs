use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};
// =================================================================================================
// Здесь ранер для всех примеров.
//
// Примеров-таргетов у `cargo` здесь нет:
// все примеры — питон-скрипты `examples/<имя>/main.py`, и запускаются они отсюда.
//
//
// Запуск:
//
// - `cargo ex <имя>`: Конкретный пример с его выводом;
//
// - `cargo exs`: Все примеры, кратко;
//
// - `cargo exv`: Все примеры, но с полным выводом из каждого.
//
// Алиас `ex` (в `.cargo/config.toml`) раскрывается в
// `run --package chillffi-py-examples --example run --`, поэтому имя примера
// приходит в `argv[1]`; `exs` и `exv` добавляют `--all` и `--verbose`.
//
// Логика (перенесена из `tests/suite.rs`):
//
//   main() -> prepare()   // Один раз: C-помощники, venv, модуль
//          -> runScript() // Пример на питоне из venv
//
//
// Почему не `build.rs`:
//
// `cargo build` и `cargo run` должны вести себя по-разному: сборка — быстро и
// чисто, запуск примера — с полным окружением. Штатного способа отличить их
// внутри `build.rs` нет:
//
// - `#[cfg(test)]` в `build.rs` не работает: Cargo компилирует build-скрипт
//   обычным бинарником и никогда — с `--test`, поэтому `cfg(test)` там всегда false;
// - `PROFILE` = "debug" и при `cargo build`, и при `cargo run` (Cargo Book:
//   "PROFILE — release for release builds, debug for other builds");
// - `CARGO_CFG_TEST` не существует (Cargo Book: "Some cfg values like test are not
//   available").
//
// Поэтому всё окружение готовится в рантайме: обычная сборка остаётся чистой.
//
//
// Где лежит `venv` и как собирается модуль:
//
// - `venv` — `<корень воркспейса>/.venv` (то есть рядом с `Cargo.toml` воркспейса);
//
// - примеры с C-исходниками компилируются в общие библиотеки;
//
// - `cdylib` (`cargo run` его не собирает — `crate-type = ["cdylib"]`) берётся
//    отдельным вложенным `cargo build --lib --package chillffi-py` в общий
//   `target-dir` воркспейса: так переиспользуются уже собранные зависимости.
// =================================================================================================
// Harness.

/// Имя пакета основного крейта — его `cdylib` собирает обвязка и ставит в `venv`.
const MainPackage: &str = "chillffi-py";

/// Флаг запуска всех примеров.
const AllFlag: &str = "--all";

/// Флаг полного вывода примеров.
const VerboseFlag: &str = "--verbose";

/// Как показывать вывод примера.
enum Output
{
  /// Поток в консоль как есть.
  Stream,
  
  /// Перехват: в консоль только статус, вывод примера при ошибке.
  Capture
}

fn main() -> ExitCode
{
  // -----------------------------------------------------------------------------------------------
  // Режим запуска: `--all` — все примеры, иначе — один пример по имени.
  
  let args: Vec<String> = env::args().skip(1).collect();

  let all: bool = args.iter().any(|arg| arg == AllFlag);
  let verbose: bool = args.iter().any(|arg| arg == VerboseFlag);

  if all {
    return runAll(verbose);
  }

  let Some(name) = args.first().filter(|name| !name.is_empty()) else
  {
    eprintln!("usage: cargo ex <example-name> | cargo exs | cargo exv");
    return ExitCode::from(2);
  };

  println!("example: {name}");

  // -----------------------------------------------------------------------------------------------
  // Подготовка окружения. Ошибка подготовки — пример не запустится.
  
  if let Err(error) = prepare()
  {
    eprintln!("Setup failed: {error}");
    return ExitCode::FAILURE;
  }

  // -----------------------------------------------------------------------------------------------
  // Сам пример.
  
  let script: PathBuf = examplesDir().join(name).join("main.py");

  if !script.exists()
  {
    eprintln!("No example '{name}': {}", script.display());
    return ExitCode::FAILURE;
  }

  match runScript(&script, Output::Stream)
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

/// Запускает все примеры подряд: `cargo exs` (кратко) или `cargo exv` (с выводом).
///
/// Подготовка окружения — один раз на все примеры, дальше каждый скрипт
/// запускается отдельно. Упавшие примеры не прерывают прогон: итог по всем
/// примерам — в конце.
///
/// Вывод: по умолчанию (`cargo exs`) — только статусы, как `cargo test`:
/// вывод примера перехватывается и печатается, только если пример упал.
/// С `--verbose` (`cargo exv`) — вывод идёт в консоль как есть: это режим для
/// `CI`, где по логу видно, на каком примере всё встало.
fn runAll(verbose: bool) -> ExitCode
{
  // -----------------------------------------------------------------------------------------------
  
  // Подготовка окружения.
  // 
  // Ошибка подготовки — примеры не запустятся.
  if let Err(error) = prepare()
  {
    eprintln!("Setup failed: {error}");
    return ExitCode::FAILURE;
  }

  // -----------------------------------------------------------------------------------------------
  // Все примеры: их собирает `exampleNames()` — подкаталоги `examples/` с
  // `main.py` внутри, по алфавиту.
  
  let names: Vec<String> = exampleNames();

  if names.is_empty()
  {
    eprintln!("No examples found in {}", examplesDir().display());
    return ExitCode::FAILURE;
  }

  println!("\nrunning {} examples:", names.len());
  // Пустая строка после заголовка — в обоих режимах одинаково.
  println!();

  // -----------------------------------------------------------------------------------------------
  // Прогон по списку: статус каждого примера — строка `... ok` / `... FAILED`,
  // упавшие собираются в `failed` и перечисляются в итогах внизу.

  let mut failed: Vec<String> = Vec::new();

  for name in &names
  {
    let script: PathBuf = examplesDir().join(name).join("main.py");

    let output: Output = if verbose { Output::Stream } else { Output::Capture };

    match runScript(&script, output)
    {
      Ok(()) => println!("example {name} ... ok"),
      Err(error) =>
      {
        println!("example {name} ... FAILED");
        println!("{error}");
        failed.push(name.clone());
      }
    }

    if verbose {
      // Пустая строка — отбивка между примерами.
      println!();
    }
  }

  let passed: usize = names.len() - failed.len();

  if !verbose {
    // Пустая строка перед итогом: в кратком режиме отбивки между примерами нет.
    println!();
  }

  if failed.is_empty()
  {
    println!("example result: ok. {passed} passed; 0 failed\n");
    return ExitCode::SUCCESS;
  }

  println!("failures:\n");

  for name in &failed {
    println!("    {name}");
  }

  println!("example result: FAILED. {passed} passed; {} failed\n", failed.len());
  ExitCode::FAILURE

  // -----------------------------------------------------------------------------------------------
}

/// Имена примеров: подкаталоги `examples/`, в которых лежит `main.py`.
///
/// Каталог `platform` — общий модуль `platformData.py`, а не пример, поэтому
/// его (и любой другой каталог без `main.py`) в список не попадает.
fn exampleNames() -> Vec<String>
{
  let mut names: Vec<String> = Vec::new();

  let Ok(entries) = fs::read_dir(examplesDir()) else {
    return names;
  };

  for entry in entries.flatten()
  {
    let path: PathBuf = entry.path();

    if path.is_dir() && path.join("main.py").exists()
    {
      if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        names.push(name.to_string());
      }
    }
  }

  names.sort();
  names
}

/// Глобальная подготовка: всё, что нужно примеру, но не нужно обычной сборке.
fn prepare() -> Result<(), String>
{
  // C-помощники для примеров (как в `chillffi/build.rs`).
  compileExamples(&examplesDir())?;

  // `virtualenv` в корне воркспейса.
  let venvPython: PathBuf = ensureVenv()?;

  // Модуль: собрать `cdylib` и поставить его в `venv`.
  //
  // Вложенная сборка ничего не запускает — рекурсии нет.
  let module: PathBuf = buildModule()?;
  installModule(&venvPython, &module)?;

  // Маркер подготовки: видно, что окружение живое.
  writeMarker()?;

  Ok(())
}

// =================================================================================================
// Окружение: пути.

/// Корень этого крейта (`chillffi-py-examples`).
fn ownDir() -> PathBuf
{
  PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Корень воркспейса — на уровень выше (`Cargo.toml` воркспейса, общий `target/`).
fn workspaceDir() -> PathBuf
{
  ownDir().parent().map(|parent| parent.to_path_buf()).unwrap_or_else(ownDir)
}

/// Каталог с примерами/тестами.
fn examplesDir() -> PathBuf
{
  ownDir().join("examples")
}

/// `virtualenv`: `<корень воркспейса>/.venv`.
fn venvDir() -> PathBuf
{
  workspaceDir().join(".venv")
}

/// Служебный каталог сборки примеров и тестов: `<корень воркспейса>/target/py-suite`.
fn suiteDir() -> PathBuf
{
  workspaceDir().join("target").join("py-suite")
}

/// Интерпретатор внутри `virtualenv` (Unix / Windows).
fn venvPython(venv: &Path) -> PathBuf
{
  if cfg!(windows) {
    venv.join("Scripts").join("python.exe")
  } else {
    venv.join("bin").join("python")
  }
}

// =================================================================================================
// Окружение: `venv`.

/// Создаёт `virtualenv`, если его ещё нет, и возвращает путь к интерпретатору.
fn ensureVenv() -> Result<PathBuf, String>
{
  let venv: PathBuf = venvDir();
  let python: PathBuf = venvPython(&venv);

  if python.exists()
  {
    println!("  venv already exists: {}", venv.display());
    return Ok(python);
  }

  println!("  creating venv {}", venv.display());

  // Интерпретатор для создания `venv`: можно указать свой.
  let base: String =
    env::var("ChillffiPython")
      .or_else(|_| env::var("PYTHON"))
      .unwrap_or_else(|_| "python3".to_string());

  let status: std::io::Result<ExitStatus> =
    Command::new(&base).args(["-m", "venv", venv.to_str().unwrap_or("./.venv")]).status();

  if !matches!(status, Ok(status) if status.success()) || !python.exists()
  {
    return Err(format!(
      "failed to create venv via '{base} -m venv {}' - set the interpreter via ChillffiPython",
      venv.display()
    ));
  }

  Ok(python)
}

// =================================================================================================
// Окружение: модуль (`cdylib`).

/// Собирает `cdylib` крейта `chillffi-py` вложенным `cargo build --lib` и возвращает путь к `.so`/`.dll`.
///
/// Вложенная сборка идёт в тот же `target-dir` и в тот же профиль, что и внешний
/// `cargo run`. Благодаря этому зависимости (`chillffi`, `pyo3`, `libffi`,
/// proc-макросы) уже собраны внешним проходом, и вложенный build компилирует
/// только сам крейт. С отдельным `target-dir` ничего не переиспользовалось — дерево
/// собиралось дважды.
///
/// Профиль: у примера нет переменной `PROFILE` (это привилегия build-скриптов),
/// поэтому ориентируемся на debug-assertions: `dev`/`test` -> профиль "test",
/// release -> профиль "release".
fn buildModule() -> Result<PathBuf, String>
{
  let workspace: PathBuf = workspaceDir();
  let release: bool = !cfg!(debug_assertions);

  let cargo: String = env::var("CARGO").unwrap_or_else(|_| "cargo".into());

  println!(
    "  building module (cargo build --lib -p {MainPackage}, profile {})",
    if release { "release" } else { "test" }
  );

  let mut command: Command = Command::new(&cargo);
  command
    .current_dir(&workspace)
    // Тот же `target-dir`, что и у внешнего `cargo run`: отдельный `--target-dir`
    // заставил бы `cargo` собрать всё дерево зависимостей заново.
    .args(["build", "--lib", "--package", MainPackage, "--message-format=json"])
    // `Cargo.lock` не трогаем — иначе два cargo будут драться за один файл.
    .arg("--locked");

  if release {
    command.arg("--release");
  } else {
    command.args(["--profile", "test"]);
  }

  // Jobserver родительского `cargo` к этому моменту уже закрыт — вложенная сборка
  // должна работать сама, иначе она встанет в ожидании свободного потока.
  command.env_remove("CARGO_MAKEFLAGS");
  command.env_remove("MAKEFLAGS");

  let output: std::io::Result<std::process::Output> = command.output();

  let Ok(output) = output else {
    return Err(format!("failed to start nested build ({cargo} build --lib)"));
  };

  let stdout: String = String::from_utf8_lossy(&output.stdout).into_owned();
  let stderr: String = String::from_utf8_lossy(&output.stderr).trim().to_string();

  if !output.status.success() {
    return Err(format!("failed to build module ({cargo} build --lib): {stderr}"));
  }

  // Путь к артефакту `cargo` сообщает сам — гадать про раскладку `target-dir` не надо.
  let module: PathBuf = artifactFromCargoJson(&stdout)
    .ok_or_else(|| "cdylib not found in nested build output".to_string())?;

  if !module.exists() {
    return Err(format!("module not found after build: {}", module.display()));
  }

  Ok(module)
}

/// Достаёт путь к `cdylib` из JSON-вывода `cargo` (`--message-format=json`).
///
/// `Cargo` печатает по одному JSON-объекту на артефакт; нам нужен тот, где
/// пакет — `chillffi-py`, а `crate_types` содержит `cdylib`. Разбираем JSON как JSON
/// (`serde_json`), а не строковым поиском: без пробелов/разделителей он ломался
/// на Windows и на новом `cargo` (`crate_types` с пробелами, `manifest_path` с `\`).
///
/// Пакет опознаём по `manifest_path` (тот же признак, что и раньше, но честным
/// сравнением путей — разделители и пробелы больше не важны). Имя артефакта —
/// из `filenames` с расширением `.so`/`.dll`/`.dylib` (`.lib`/`.d` пропускаем).
fn artifactFromCargoJson(json: &str) -> Option<PathBuf>
{
  let manifest: PathBuf = workspaceDir().join(MainPackage).join("Cargo.toml");

  for line in json.lines()
  {
    let Ok(message) = serde_json::from_str::<Value>(line) else { continue; };

    if message.get("reason").and_then(Value::as_str) != Some("compiler-artifact") { continue; }
    if !isCdylib(&message) { continue; }

    let Some(manifestPath) = message.get("manifest_path").and_then(Value::as_str) else { continue; };
    if !samePath(Path::new(manifestPath), &manifest) { continue; }

    let Some(filenames) = message.get("filenames").and_then(Value::as_array) else { continue; };

    for filename in filenames
    {
      let Some(filename) = filename.as_str() else { continue; };
      let extension: Option<&str> = Path::new(filename).extension().and_then(|extension| extension.to_str());

      if matches!(extension, Some("so") | Some("dll") | Some("dylib"))
      {
        return Some(PathBuf::from(filename));
      }
    }
  }

  None
}

/// Есть ли в сообщении `crate_types` тип `cdylib` (в самом сообщении или в `target`).
fn isCdylib(message: &Value) -> bool
{
  let types: Option<&Value> =
    message.get("crate_types").or_else(|| message.get("target").and_then(|target| target.get("crate_types")));

  types
    .and_then(Value::as_array)
    .is_some_and(|types| types.iter().any(|kind| kind.as_str() == Some("cdylib")))
}

/// Один и тот же путь? Сравниваем после canonicalize, если он возможен:
/// разделители (`/` и `\`) Path учитывает сам, регистр буквы диска на Windows — нет.
fn samePath(left: &Path, right: &Path) -> bool
{
  match (left.canonicalize(), right.canonicalize())
  {
    (Ok(left), Ok(right)) => left == right,
    _ => left == right,
  }
}

/// Имя файла модуля в `site-packages`: `chillffi.so` / `chillffi.pyd`.
fn moduleFileName() -> String
{
  if cfg!(windows) {
    "chillffi.pyd".to_string()
  } else {
    "chillffi.so".to_string()
  }
}

/// Ставит модуль в `virtualenv` (то же, что `maturin develop`).
fn installModule(venvPython: &Path, module: &Path) -> Result<(), String>
{
  let output: std::io::Result<std::process::Output> =
    Command::new(venvPython).args(["-c", "import sysconfig; print(sysconfig.get_paths()['purelib'])"]).output();

  let Ok(output) = output else {
    return Err(format!("failed to get site-packages from {}", venvPython.display()));
  };

  if !output.status.success() {
    return Err(format!("failed to get site-packages from {}", venvPython.display()));
  }

  let purelib: PathBuf = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim().to_string());
  let target: PathBuf = purelib.join(moduleFileName());

  if let Some(parent) = target.parent() {
    let _ = fs::create_dir_all(parent);
  }

  if fs::copy(module, &target).is_err() {
    return Err(format!("failed to copy module to {}", target.display()));
  }

  println!("  module installed: {}", target.display());
  Ok(())
}

/// Маркер `тестовое окружение подготовлено` — `<корень воркспейса>/target/py-suite/prepared.txt`.
fn writeMarker() -> Result<(), String>
{
  let dir: PathBuf = suiteDir();

  if fs::create_dir_all(&dir).is_err() {
    return Err(format!("failed to create {}", dir.display()));
  }

  let marker: PathBuf = dir.join("prepared.txt");
  let content: String = format!("profile={}\n", if cfg!(debug_assertions) { "debug" } else { "release" });

  if fs::write(&marker, content).is_err() {
    return Err(format!("failed to write {}", marker.display()));
  }

  Ok(())
}

// =================================================================================================
// Окружение: C-помощники.

/// Флаги и расширение общей библиотеки для текущей платформы.
#[cfg(not(windows))]
const fn sharedLibSpec() -> (&'static [&'static str], &'static str)
{
  #[cfg(target_os = "macos")]
  {
    (&["-dynamiclib"], "dylib")
  }
  #[cfg(not(target_os = "macos"))]
  {
    (&["-shared", "-fPIC"], "so")
  }
}

/// Компилирует все `.c` из каталога примеров в общие библиотеки.
fn compileExamples(dir: &Path) -> Result<(), String>
{
  if !dir.exists() {
    return Ok(());
  }

  // Каталог для `.obj`/`.lib` на Windows: у примера нет `OUT_DIR` (`build.rs` удалён),
  // поэтому свой — рядом с остальными тестовыми артефактами.
  #[cfg(windows)]
  let _ = fs::create_dir_all(objDir());

  compileDir(dir)
}

/// Рекурсивный обход каталога в поисках `.c`.
fn compileDir(dir: &Path) -> Result<(), String>
{
  let Ok(entries) = fs::read_dir(dir) else {
    return Ok(());
  };

  for entry in entries.flatten()
  {
    let path: PathBuf = entry.path();

    if path.is_dir() {
      compileDir(&path)?; continue;
    }
    if path.extension().and_then(|extension| extension.to_str()) != Some("c") {
      continue;
    }

    let stem: &str = path.file_stem().unwrap().to_str().unwrap();

    #[cfg(windows)]
    let output: PathBuf = path.with_file_name(format!("lib{stem}.dll"));
    #[cfg(not(windows))]
    let output: PathBuf =
    {
      let (_, ext) = sharedLibSpec();
      path.with_file_name(format!("lib{stem}.{ext}"))
    };

    if isFresh(&path, &output) {
      continue;
    }

    #[cfg(windows)]
    let compiled: bool = compileWindows(&path, &output, stem);
    #[cfg(not(windows))]
    let compiled: bool = compileUnix(&path, &output);

    if !compiled {
      return Err(format!("failed to compile {}", path.display()));
    }
  }

  Ok(())
}

/// Компиляция общей библиотеки Unix-ом.
#[cfg(not(windows))]
fn compileUnix(source: &Path, output: &Path) -> bool
{
  let (flags, _) = sharedLibSpec();
  let compiler: String = env::var("CC").unwrap_or_else(|_| "cc".into());
  let status: std::io::Result<ExitStatus> = Command::new(compiler)
    .args(flags)
    .arg("-o")
    .arg(output)
    .arg(source)
    .status();

  matches!(status, Ok(status) if status.success())
}

/// Компиляция общей библиотеки `MSVC`.
#[cfg(windows)]
fn compileWindows(source: &Path, output: &Path, stem: &str) -> bool
{
  // Отличие от `build.rs`: переменной окружения `TARGET` у примера нет (её получают
  // только build-скрипты) — тройку цели собираем на этапе компиляции.
  let target: String = targetTriple().to_string();

  // `OUT_DIR` — тоже только для build-скриптов, поэтому свой каталог.
  let outDir: PathBuf = objDir();

  let mut command: Command = cc::windows_registry::find(&target, "cl.exe")
    .unwrap_or_else(|| Command::new("cl.exe"));

  let status: std::io::Result<ExitStatus> = command
    .arg("/nologo")
    .arg("/MD")
    .arg("/LD")
    .arg(format!("/Fe:{}", output.display()))
    .arg(format!("/Fo{}{}", outDir.display(), std::path::MAIN_SEPARATOR))
    .arg(source)
    .arg("/link")
    .arg(format!("/IMPLIB:{}", outDir.join(format!("{stem}.lib")).display()))
    .status();

  matches!(status, Ok(status) if status.success())
}

/// Тройка цели для поиска `cl.exe` в реестре (`x86_64-pc-windows-msvc` и т.п.).
///
/// В `build.rs` она бралась из переменной окружения `TARGET` — у примера такой
/// переменной нет, поэтому собираем из `cfg!` на этапе компиляции.
#[cfg(windows)]
const fn targetTriple() -> &'static str
{
  if cfg!(target_env = "gnu") {
    if cfg!(target_arch = "aarch64") { "aarch64-pc-windows-gnu" }
    else { "x86_64-pc-windows-gnu" }
  }
  else if cfg!(target_arch = "aarch64") { "aarch64-pc-windows-msvc" }
  else if cfg!(target_arch = "x86") { "i686-pc-windows-msvc" }
  else { "x86_64-pc-windows-msvc" }
}

/// Каталог для объектных файлов и `.lib` на Windows: `<корень воркспейса>/target/py-suite/obj`.
#[cfg(windows)]
fn objDir() -> PathBuf
{
  suiteDir().join("obj")
}

/// Свежее ли время сборки: `.so` не старше исходника.
fn isFresh(source: &Path, output: &Path) -> bool
{
  let (Ok(sourceMeta), Ok(outputMeta)) =
    (fs::metadata(source), fs::metadata(output)) else { return false; };
  let (Ok(sourceTime), Ok(outputTime)) =
    (sourceMeta.modified(), outputMeta.modified()) else { return false; };
  outputTime >= sourceTime
}

// =================================================================================================
// Запуск примера.

/// Запускает питон-скрипт примера интерпретатором из `venv`.
///
/// `Output::Stream` — вывод идёт в консоль как есть: видно всё, включая
/// зависание примера (режим для `CI`). `Output::Capture` — вывод перехватывается
/// и показывается, только если пример упал (краткий режим, как `cargo test`).
fn runScript(script: &Path, output: Output) -> Result<(), String>
{
  let python: PathBuf = venvPython(&venvDir());

  let mut command: Command = Command::new(&python);
  command
    .arg("-u")
    .arg(script)
    .current_dir(workspaceDir());

  match output
  {
    Output::Stream =>
    {
      let status: std::io::Result<ExitStatus> = command.status();

      match status
      {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{}: {status}", script.display())),
        Err(error) => Err(format!(
          "failed to run {} ({}): {error}",
          script.display(),
          python.display()
        )),
      }
    }
    Output::Capture =>
    {
      let output: std::io::Result<std::process::Output> = command.output();

      let Ok(output) = output else {
        return Err(format!("failed to run {}", script.display()));
      };

      if output.status.success() {
        return Ok(());
      }

      // Вывод примера — часть сообщения об ошибке: в кратком режиме больше
      // нечего показать, поэтому терять его нельзя.
      let stdout: String = String::from_utf8_lossy(&output.stdout).into_owned();
      let stderr: String = String::from_utf8_lossy(&output.stderr).into_owned();

      let mut message: String = format!("{}: {}", script.display(), output.status);

      for stream in [&stdout, &stderr]
      {
        let text: &str = stream.trim_end();

        if !text.is_empty() {
          message.push('\n');
          message.push_str(text);
        }
      }

      Err(message)
    }
  }
}

// =================================================================================================
