use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};
// =================================================================================================
// Здесь общий ранер примеров и тестов.
//
// Раньше механизм жил в двух копиях — в `examples/run.rs` и в `tests/suite.rs`.
// Работают они одинаково, поэтому сам механизм собран здесь, а таргеты этого
// крейта оставляют себе только то, что у них действительно различается:
// контракт аргументов (`cargo ex/exs/exv` у примеров, `cargo test/testv` у тестов)
// и слова в выводе (`example` / `test`).
//
// Схема:
//
//   Harness::at(<каталог скриптов>)  // `examples/` у примеров, `tests/` у тестов
//      -> prepare()   // Один раз: C-помощники, `venv`, модуль
//      -> runAll()    // Все скрипты подряд: кратко или с полным выводом
//      -> runScript() // Один скрипт на Python из `venv`.
//
//
// Почему так:
//
// Примеры и тесты — одно и то же: скрипты в каталоге с `main.py`.
// Различаются они только контрактом аргументов и словами в выводе, поэтому живут
// в одном крейте `chillffi-py-suite`: либа с общим механизмом (`src/lib.rs`) и два
// таргета-входа — `examples/run.rs` и `tests/suite.rs`.
//
// Механизм нужен только в dev-режиме: таргеты компилируются при
// `cargo run --example` и `cargo test`, а не при обычной сборке — поэтому он и лежит
// в либе, а не в `build.rs` (почему так нельзя — ниже).
//
//
// Почему не `build.rs`:
//
// `cargo build` и `cargo run`/`cargo test` должны вести себя по-разному: сборка — быстро и
// чисто, запуск примера или теста — с полным окружением. Штатного способа отличить их
// внутри `build.rs` нет:
//
// - `#[cfg(test)]` в `build.rs` не работает: Cargo компилирует build-скрипт
//   обычным бинарником и никогда — с `--test`, поэтому `cfg(test)` там всегда false;
// - `PROFILE` = `debug` и при `cargo build`, и при `cargo run` (Cargo Book:
//   `PROFILE — release for release builds, debug for other builds`);
// - `CARGO_CFG_TEST` не существует (Cargo Book: `Some cfg values like test are not available`).
//
// Поэтому всё окружение готовится в рантайме: обычная сборка остаётся чистой.
//
//
// Где лежит `venv` и как собирается модуль:
//
// - `venv` — `<корень воркспейса>/.venv` (то есть рядом с `Cargo.toml` воркспейса);
//
// - примеры и тесты с C-исходниками компилируются в общие библиотеки;
//
// - `cdylib` (`cargo run` его не собирает — `crate-type = ["cdylib"]`) берётся
//    отдельным вложенным `cargo build --lib --package chillffi-py` в общий
//   `target-dir` воркспейса: так переиспользуются уже собранные зависимости.
//
// Пути у обвязки — без `env!("CARGO_MANIFEST_DIR")`: каталог скриптов у примеров
// и у тестов разный, поэтому он приходит снаружи (`Harness::at`); корень крейта,
// корень воркспейса и остальные пути выводятся из него.
// =================================================================================================
// Harness.

/// Имя пакета основного крейта — его `cdylib` собирает обвязка и ставит в `venv`.
const MainPackage: &str = "chillffi-py";

/// Флаг полного вывода скриптов (`cargo exv` / `cargo testv`).
pub const VerboseFlag: &str = "--verbose";

/// Как показывать вывод скрипта.
#[derive(Clone, Copy)]
pub enum Output
{
  /// Поток в консоль как есть.
  Stream,
  
  /// Перехват: в консоль только статус, вывод скрипта при ошибке.
  Capture
}

/// Слова в выводе прогона: чем назвать один скрипт и все скрипты вместе.
///
/// У примеров и тестов они разные:
/// 
/// - `example {name} ... ok` против `test {name} ... ok`;
/// 
/// - `running {n} examples:` против `running {n} python tests:`.
/// 
#[derive(Clone, Copy)]
pub struct Labels
{
  /// Один скрипт: `example {name} ... ok`, `example result: ...`.
  pub item: &'static str,

  /// Скрипты в сообщении об ошибке: `No tests found in ...`.
  pub plural: &'static str,

  /// Все скрипты в заголовке прогона: `running 12 python tests:`.
  pub list: &'static str
}

/// Слова для примеров: `example ... ok`, `running {n} examples:`.
pub const Examples: Labels = Labels { item: "example", plural: "examples", list: "examples" };

/// Слова для тестов: `test ... ok`, `running {n} python tests:`.
pub const Tests: Labels = Labels { item: "test", plural: "tests", list: "python tests" };

/// Обвязка запуска скриптов одного каталога.
///
/// Хранит каталог скриптов (`examples/` или `tests/` этого крейта) — всё остальное
/// (корень крейта, корень воркспейса, `venv`, служебные каталоги) выводится из него.
pub struct Harness
{
  /// Каталог скриптов: `examples/` или `tests/` этого крейта.
  scripts: PathBuf
}

impl Harness
{
  /// Обвязка по каталогу скриптов: `Harness::at(&examplesDir())` у крейта
  /// примеров, `Harness::at(&testsDir())` у крейта тестов.
  pub fn at(scripts: &Path) -> Self
  {
    Self {
      scripts: scripts.to_path_buf()
    }
  }

  /// Путь к скрипту: `<каталог скриптов>/<имя>/main.py`.
  pub fn scriptPath(&self, name: &str) -> PathBuf
  {
    self.scripts.join(name).join("main.py")
  }

  /// Имена скриптов: подкаталоги каталога скриптов, в которых лежит `main.py`.
  ///
  /// Каталог `platform` — общий модуль `platformData.py`, а не пример, поэтому
  /// его (и любой другой каталог без `main.py`) в список не попадает.
  fn scriptNames(&self) -> Vec<String>
  {
    let mut names: Vec<String> = Vec::new();

    let Ok(entries) = fs::read_dir(&self.scripts) else {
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

  /// Глобальная подготовка: всё, что нужно скриптам, но не нужно обычной сборке.
  pub fn prepare(&self) -> Result<(), String>
  {
    // C-помощники для примеров и тестов.
    self.compileHelpers()?;

    // `virtualenv` в корне воркспейса.
    let venvPython: PathBuf = self.ensureVenv()?;

    // Модуль: собрать `cdylib` и поставить его в `venv`.
    //
    // Вложенная сборка ничего не запускает — рекурсии нет.
    let module: PathBuf = self.buildModule()?;
    installModule(&venvPython, &module)?;

    // Маркер подготовки: видно, что окружение живое.
    self.writeMarker()?;

    Ok(())
  }

  /// Запускает все скрипты подряд: кратко или с полным выводом.
  ///
  /// Подготовка окружения — один раз на все скрипты, дальше каждый скрипт
  /// запускается отдельно. Упавшие скрипты не прерывают прогон: итог по всем
  /// скриптам — в конце.
  ///
  /// Вывод: по умолчанию — только статусы, как `cargo test`: вывод скрипта
  /// перехватывается и печатается, только если скрипт упал. С `--verbose`
  /// (`cargo exv` / `cargo testv`) — вывод идёт в консоль как есть: это режим
  /// для `CI`, где по логу видно, на каком скрипте всё встало.
  ///
  /// Слова в выводе (`example ... ok` / `test ... ok`) — из `labels`.
  pub fn runAll(&self, verbose: bool, labels: &Labels) -> ExitCode
  {
    // -----------------------------------------------------------------------------------------------
    
    // Подготовка окружения.
    // 
    // Ошибка подготовки — скрипты не запустятся.
    if let Err(error) = self.prepare()
    {
      eprintln!("Setup failed: {error}");
      return ExitCode::FAILURE;
    }

    // -----------------------------------------------------------------------------------------------
    // Все скрипты: их собирает `scriptNames()` — подкаталоги каталога скриптов
    // с `main.py` внутри, по алфавиту.
    
    let names: Vec<String> = self.scriptNames();

    if names.is_empty()
    {
      eprintln!("No {} found in {}", labels.plural, self.scripts.display());
      return ExitCode::FAILURE;
    }

    println!("\nrunning {} {}:", names.len(), labels.list);
    println!();

    // -----------------------------------------------------------------------------------------------
    // Прогон по списку: статус каждого скрипта — строка `... ok` / `... FAILED`,
    // упавшие собираются в `failed` и перечисляются в итогах внизу.

    let mut failed: Vec<String> = Vec::new();

    for name in &names
    {
      let script: PathBuf = self.scriptPath(name);

      let output: Output = if verbose { Output::Stream } else { Output::Capture };

      match self.runScript(&script, output)
      {
        Ok(()) => println!("{} {name} ... ok", labels.item),
        Err(error) =>
        {
          println!("{} {name} ... FAILED", labels.item);
          println!("{error}");
          failed.push(name.clone());
        }
      }

      if verbose {
        // Пустая строка — отбивка между скриптами.
        println!();
      }
    }

    let passed: usize = names.len() - failed.len();

    if !verbose {
      // Пустая строка перед итогом: в кратком режиме отбивки между скриптами нет.
      println!();
    }

    if failed.is_empty()
    {
      println!("{} result: ok. {passed} passed; 0 failed\n", labels.item);
      return ExitCode::SUCCESS;
    }

    println!("failures:\n");

    for name in &failed {
      println!("    {name}");
    }

    println!("{} result: FAILED. {passed} passed; {} failed\n", labels.item, failed.len());
    ExitCode::FAILURE

    // -----------------------------------------------------------------------------------------------
  }
}

// =================================================================================================
// Окружение: пути.

impl Harness
{
  /// Корень крейта (`chillffi-py-suite`) —
  /// на уровень выше каталога скриптов.
  fn crateDir(&self) -> PathBuf
  {
    self.scripts.parent().map(|parent| parent.to_path_buf()).unwrap_or_else(|| self.scripts.clone())
  }

  /// Корень воркспейса — на уровень выше (`Cargo.toml` воркспейса, общий `target/`).
  fn workspaceDir(&self) -> PathBuf
  {
    self.crateDir().parent().map(|parent| parent.to_path_buf()).unwrap_or_else(|| self.crateDir())
  }

  /// `virtualenv`: `<корень воркспейса>/.venv`.
  fn venvDir(&self) -> PathBuf
  {
    self.workspaceDir().join(".venv")
  }

  /// Служебный каталог сборки примеров и тестов: `<корень воркспейса>/target/py-suite`.
  fn suiteDir(&self) -> PathBuf
  {
    self.workspaceDir().join("target").join("py-suite")
  }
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

impl Harness
{
  /// Создаёт `virtualenv`, если его ещё нет, и возвращает путь к интерпретатору.
  fn ensureVenv(&self) -> Result<PathBuf, String>
  {
    let venv: PathBuf = self.venvDir();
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
}

// =================================================================================================
// Окружение: модуль (`cdylib`).

impl Harness
{
  /// Собирает `cdylib` крейта `chillffi-py` вложенным `cargo build --lib` и возвращает путь к `.so`/`.dll`.
  ///
  /// Вложенная сборка идёт в тот же `target-dir` и в тот же профиль, что и внешний
  /// `cargo run`/`cargo test`, поэтому зависимости уже собраны и вложенный build
  /// компилирует только сам крейт. С отдельным `target-dir` ничего не
  /// переиспользовалось — дерево собиралось дважды.
  ///
  /// Профиль: у таргета нет переменной `PROFILE` (это привилегия build-скриптов),
  /// поэтому ориентируемся на debug-assertions: `dev`/`test` -> профиль "test",
  /// release -> профиль "release".
  fn buildModule(&self) -> Result<PathBuf, String>
  {
    let workspace: PathBuf = self.workspaceDir();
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
      // `Cargo.lock` не трогаем — иначе два `cargo` будут драться за один файл.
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
    let module: PathBuf = self.artifactFromCargoJson(&stdout)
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
  fn artifactFromCargoJson(&self, json: &str) -> Option<PathBuf>
  {
    let manifest: PathBuf = self.workspaceDir().join(MainPackage).join("Cargo.toml");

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

  /// Маркер `тестовое окружение подготовлено` — `<корень воркспейса>/target/py-suite/prepared.txt`.
  fn writeMarker(&self) -> Result<(), String>
  {
    let dir: PathBuf = self.suiteDir();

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

impl Harness
{
  /// Компилирует все `.c` из каталога скриптов (примеров или тестов) в общие библиотеки.
  fn compileHelpers(&self) -> Result<(), String>
  {
    if !self.scripts.exists() {
      return Ok(());
    }

    // Каталог для `.obj`/`.lib` на Windows: у таргета нет `OUT_DIR`
    // (это привилегия build-скриптов), поэтому свой — рядом с остальными тестовыми артефактами.
    #[cfg(windows)]
    let _ = fs::create_dir_all(self.objDir());

    self.compileDir(&self.scripts)
  }

  /// Рекурсивный обход каталога в поисках `.c`.
  fn compileDir(&self, dir: &Path) -> Result<(), String>
  {
    let Ok(entries) = fs::read_dir(dir) else {
      return Ok(());
    };

    for entry in entries.flatten()
    {
      let path: PathBuf = entry.path();

      if path.is_dir() {
        self.compileDir(&path)?; continue;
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
      let compiled: bool = self.compileWindows(&path, &output, stem);
      #[cfg(not(windows))]
      let compiled: bool = compileUnix(&path, &output);

      if !compiled {
        return Err(format!("failed to compile {}", path.display()));
      }
    }

    Ok(())
  }

  /// Компиляция общей библиотеки `MSVC`.
  #[cfg(windows)]
  fn compileWindows(&self, source: &Path, output: &Path, stem: &str) -> bool
  {
    // Переменной окружения `TARGET` у таргета нет (её получают только
    // build-скрипты) — тройку цели собираем на этапе компиляции.
    let target: String = targetTriple().to_string();

    // `OUT_DIR` — тоже только для build-скриптов, поэтому свой каталог.
    let outDir: PathBuf = self.objDir();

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

  /// Каталог для объектных файлов и `.lib` на Windows: `<корень воркспейса>/target/py-suite/obj`.
  #[cfg(windows)]
  fn objDir(&self) -> PathBuf
  {
    self.suiteDir().join("obj")
  }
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

/// Тройка цели для поиска `cl.exe` в реестре (`x86_64-pc-windows-msvc` и т.п.).
///
/// В `build.rs` она бралась из переменной окружения `TARGET` — у таргета такой
/// переменной нет, поэтому собираем из `cfg!` на этапе компиляции.
/// todo Упоминание `build.rs`, надо бы перефразировать.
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
// Запуск скрипта.

impl Harness
{
  /// Запускает Python-скрипт (пример или тест) интерпретатором из `venv`.
  ///
  /// `Output::Stream` — вывод идёт в консоль как есть: видно всё, включая
  /// зависание скрипта (режим для `CI`).
  /// 
  /// `Output::Capture` — вывод перехватывается и показывается, только если
  /// скрипт упал (краткий режим, как `cargo test`).
  pub fn runScript(&self, script: &Path, output: Output) -> Result<(), String>
  {
    let python: PathBuf = venvPython(&self.venvDir());

    let mut command: Command = Command::new(&python);
    command
      .arg("-u")
      .arg(script)
      .current_dir(self.workspaceDir());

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

        // Вывод скрипта — часть сообщения об ошибке: в кратком режиме больше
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
}

// =================================================================================================
