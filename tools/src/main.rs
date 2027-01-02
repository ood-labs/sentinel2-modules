//! `cargo module <build|test|install|remove> <module>`, and `cargo module list`.
//!
//! Installing copies the built module into Sentinel 2's own folder for modules, `.sentinel/store` in your home folder.
//! It replaces and removes only what it put there itself, which it knows by a file named `.from-sentinel2-modules`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, io};

const USAGE: &str = "cargo module list
cargo module build <module>     builds modules/<module>
cargo module test <module>      runs its tests on this computer
cargo module install <module>   builds it and puts it into your Sentinel 2
cargo module remove <module>    takes it out again";
const OURS: &str = ".from-sentinel2-modules";
/// What a module's folder holds for its author alone.
const FOR_THE_AUTHOR: [&str; 9] = ["src", "wit", "target", "tests", "fixtures", "Cargo.toml", "Cargo.lock", "README.md", "picture.png"];

type Outcome<T> = Result<T, String>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("tools/ stands in the repository").to_path_buf()
}

fn said(path: &Path, error: io::Error) -> String {
    format!("{}: {error}", path.display())
}

fn modules() -> Outcome<Vec<String>> {
    let folder = root().join("modules");
    let mut names = Vec::new();
    for entry in fs::read_dir(&folder).map_err(|error| said(&folder, error))? {
        let entry = entry.map_err(|error| said(&folder, error))?;
        if entry.path().join("sentinel.toml").is_file() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// The module's folder; its name is one of the folders in modules/, so it leads nowhere else.
fn folder_of(name: &str) -> Outcome<PathBuf> {
    let names = modules()?;
    if !names.iter().any(|known| known == name) {
        return Err(format!("there is no module named {name}. There are: {}", names.join(", ")));
    }
    Ok(root().join("modules").join(name))
}

fn cargo(arguments: &[&str], module: &Path) -> Outcome<()> {
    let done = Command::new("cargo")
        .args(arguments)
        .arg("--manifest-path")
        .arg(module.join("Cargo.toml"))
        .current_dir(root())
        .status()
        .map_err(|error| format!("cargo doesn't start: {error}"))?;
    if done.success() {
        Ok(())
    } else {
        Err(format!("cargo {} failed", arguments.join(" ")))
    }
}

/// The libraries stay at the versions in `Cargo.lock`. A new module has none yet: its first build writes it.
fn with_lock<'a>(arguments: &[&'a str], folder: &Path) -> Vec<&'a str> {
    let locked = folder.join("Cargo.lock").is_file().then_some("--locked");
    arguments.iter().copied().chain(locked).collect()
}

fn component_is_there() -> bool {
    Command::new("cargo").args(["component", "--version"]).output().is_ok_and(|output| output.status.success())
}

/// Whether the module is shaders and a manifest alone, which Sentinel 2 reads as they are.
fn has_no_code(folder: &Path) -> bool {
    !folder.join("Cargo.toml").is_file()
}

/// Builds the module and answers the file it made, none for one with no code.
fn build(name: &str) -> Outcome<Option<PathBuf>> {
    let folder = folder_of(name)?;
    if has_no_code(&folder) {
        return Ok(None);
    }
    if !component_is_there() {
        return Err("cargo-component is missing. Install it once, which takes a few minutes:\n  \
                    cargo install cargo-component --version 0.21.1 --locked"
            .into());
    }
    cargo(&with_lock(&["component", "build", "--release"], &folder), &folder)?;
    let target = env::var_os("CARGO_TARGET_DIR").map_or_else(|| folder.join("target"), |set| root().join(set));
    let built = target.join("wasm32-wasip1").join("release").join(format!("{}.wasm", name.replace('-', "_")));
    if built.is_file() {
        Ok(Some(built))
    } else {
        Err(format!("the build made no {}", built.display()))
    }
}

fn test(name: &str) -> Outcome<()> {
    let folder = folder_of(name)?;
    if has_no_code(&folder) {
        return Err(format!("{name} is shaders and settings alone, so it has no tests. Install it and look."));
    }
    if !folder.join("src/bindings.rs").is_file() {
        build(name)?; // it writes src/bindings.rs, which the tests need too
    }
    cargo(&with_lock(&["test"], &folder), &folder)
}

fn home() -> Outcome<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|home| home.is_absolute() && home.is_dir())
        .ok_or_else(|| format!("{name} names no home folder"))
}

fn store_folder(name: &str) -> Outcome<PathBuf> {
    folder_of(name)?;
    Ok(home()?.join(".sentinel").join("store").join(name))
}

fn copy(from: &Path, to: &Path) -> Outcome<()> {
    fs::create_dir_all(to).map_err(|error| said(to, error))?;
    for entry in fs::read_dir(from).map_err(|error| said(from, error))? {
        let entry = entry.map_err(|error| said(from, error))?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if from.is_dir() {
            copy(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|error| said(&from, error))?;
        }
    }
    Ok(())
}

/// Clears what an earlier install left; anything else in its place stays.
fn clear(store: &Path) -> Outcome<bool> {
    if !store.exists() {
        return Ok(false);
    }
    if !store.join(OURS).is_file() || fs::symlink_metadata(store).is_ok_and(|about| about.is_symlink()) {
        return Err(format!("{} wasn't put there by this tool, so it stays. Move it away first.", store.display()));
    }
    fs::remove_dir_all(store).map_err(|error| said(store, error))?;
    Ok(true)
}

fn install(name: &str) -> Outcome<()> {
    let (built, folder, store) = (build(name)?, folder_of(name)?, store_folder(name)?);
    clear(&store)?;
    let first = store.parent().is_some_and(|modules| !modules.exists());
    fs::create_dir_all(&store).map_err(|error| said(&store, error))?;
    let mark = store.join(OURS);
    fs::write(&mark, "Put here by `cargo module install` of sentinel2-modules.\n").map_err(|error| said(&mark, error))?;
    for entry in fs::read_dir(&folder).map_err(|error| said(&folder, error))? {
        let entry = entry.map_err(|error| said(&folder, error))?;
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with('.') || file == "sentinel.toml" || FOR_THE_AUTHOR.contains(&file.as_str()) {
            continue;
        }
        if entry.path().is_dir() {
            copy(&entry.path(), &store.join(&file))?;
        } else {
            fs::copy(entry.path(), store.join(&file)).map_err(|error| said(&entry.path(), error))?;
        }
    }
    if let Some(built) = built {
        let code = store.join("module.wasm");
        fs::copy(&built, &code).map_err(|error| said(&code, error))?;
    }
    // Last: Sentinel lists the folder once its manifest is there.
    let manifest = store.join("sentinel.toml");
    fs::copy(folder.join("sentinel.toml"), &manifest).map_err(|error| said(&manifest, error))?;
    println!("Installed into {}", store.display());
    if first {
        println!("This is your first module: open your project again or restart Sentinel 2.");
    }
    Ok(())
}

fn run() -> Outcome<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list"] => {
            for name in modules()? {
                println!("{name}");
            }
            Ok(())
        }
        ["build", name] => build(name).map(|built| match built {
            Some(built) => println!("{}", built.display()),
            None => println!("{name} is shaders and settings alone: there is nothing to build."),
        }),
        ["test", name] => test(name),
        ["install", name] => install(name),
        ["remove", name] => {
            let store = store_folder(name)?;
            println!("{}", if clear(&store)? { "Removed." } else { "It wasn't installed." });
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
