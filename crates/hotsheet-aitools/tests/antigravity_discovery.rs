//! Real-process regression: an IDE launcher may also occupy `agy` on PATH.

#[path = "../../test-support/first_launch.rs"]
mod first_launch;

/// The bundled Antigravity manifest's fallback catalog size (HS2-1W3FKC: agy 1.5.10's
/// `agy models`).
const BUNDLED: usize = 8;

/// Copy the native fixture to `to` and launch the copy once to completion (HS2-F5A9XA).
///
/// Discovery probes `agy --version` under the production probe deadline (5 s, HS2-BH3M53).
/// macOS assesses every newly copied executable on its first launch, and under a loaded
/// workspace run that wait alone once exceeded the deadline: the probe failed and discovery
/// kept the cached catalog. Waiting for the first launch here, without any deadline, leaves
/// the probe timing only the fixture itself (HS2-04D6DW). The launch appends `--version` to
/// the fixture marker, which no assertion counts.
fn install_native(native: &std::path::Path, to: &std::path::Path) {
    std::fs::copy(native, to).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(to, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    first_launch::launched(to, &["--version"]);
}

#[cfg(unix)]
#[test]
fn native_cli_is_probed_and_ide_launcher_is_never_executed() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let marker = temp.path().join("launched");
    let agy = bin.join("agy");
    let ide = format!("#!/bin/sh\nprintf ide >> '{}'\n", marker.display());
    fs::write(&agy, &ide).unwrap();
    fs::set_permissions(&agy, fs::Permissions::from_mode(0o755)).unwrap();

    // Compile a small native fixture before altering PATH. A script cannot masquerade
    // as the documented native CLI merely by setting its executable permission.
    let source = temp.path().join("agent.rs");
    fs::write(&source, r#"
fn main() {
    use std::io::Write;
    let arg = std::env::args().nth(1).unwrap_or_default();
    let marker = std::env::var("AGY_FIXTURE_MARKER").unwrap();
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(marker).unwrap();
    writeln!(log, "{arg}").unwrap();
    match arg.as_str() {
        "--version" => println!("agy {}", std::env::var("AGY_FIXTURE_VERSION").unwrap_or_else(|_| "1".into())),
        "models" => match std::env::var("AGY_FIXTURE_MODE").unwrap_or_default().as_str() {
            "unsupported" => { eprintln!("models unavailable"); std::process::exit(2); }
            "new" => println!("gemini-new-high    Gemini New (High)"),
            _ => println!("gemini-live-high     Gemini Live (High)\ngemini-live-medium   Gemini Live (Medium)"),
        },
        _ => std::process::exit(2),
    }
}
"#).unwrap();
    let native = temp.path().join("native-agy");
    assert!(
        Command::new("rustc")
            .arg("--edition=2024")
            .arg(&source)
            .arg("-o")
            .arg(&native)
            .status()
            .unwrap()
            .success()
    );

    // This is the only test in its integration binary, so HOME/PATH mutations
    // cannot interfere with parallel unit tests.
    let previous_path = std::env::var_os("PATH");
    let previous_home = std::env::var_os("HOME");
    let previous_trusted_dir = std::env::var_os("HOTSHEET_ANTIGRAVITY_CLI_DIR");
    unsafe {
        std::env::set_var("PATH", &bin);
        std::env::set_var("HOME", &home);
        std::env::remove_var("HOTSHEET_ANTIGRAVITY_CLI_DIR");
        // HS2-7W3D7V: this test probes fixture tools, so it opts back into probing.
        std::env::remove_var(hotsheet_aitools::AI_TOOL_PROBES_ENV);
        std::env::set_var("AGY_FIXTURE_MARKER", &marker);
    }
    let mut cache = hotsheet_aitools::ModelCatalogCache::default();
    let discover = |cache: &mut hotsheet_aitools::ModelCatalogCache, refresh| {
        hotsheet_aitools::discover_ai_tool_descriptors(&[], cache, refresh)
            .into_iter()
            .find(|tool| tool.id == "antigravity")
            .unwrap()
    };
    for refresh in [false, false, true] {
        let tool = discover(&mut cache, refresh);
        assert_eq!(tool.default_model.as_deref(), Some("gemini-helium-medium"));
        assert_eq!(tool.models.len(), BUNDLED);
        assert!(!marker.exists(), "discovery launched the IDE script");
    }

    fs::remove_file(&agy).unwrap();
    install_native(&native, &agy);
    unsafe { std::env::set_var("AGY_FIXTURE_MODE", "unsupported") };
    assert_eq!(discover(&mut cache, false).models.len(), BUNDLED);
    unsafe { std::env::set_var("AGY_FIXTURE_MODE", "live") };
    assert_eq!(
        discover(&mut cache, false).models.len(),
        BUNDLED,
        "failed catalog is cached"
    );
    assert_eq!(
        fs::read_to_string(&marker)
            .unwrap()
            .matches("models")
            .count(),
        1
    );
    let live = discover(&mut cache, true);
    assert_eq!(
        live.models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["gemini-live-high", "gemini-live-medium"]
    );
    assert_eq!(
        fs::read_to_string(&marker)
            .unwrap()
            .matches("models")
            .count(),
        2
    );
    assert_eq!(discover(&mut cache, false).models, live.models);
    assert_eq!(
        fs::read_to_string(&marker)
            .unwrap()
            .matches("models")
            .count(),
        2
    );

    unsafe {
        std::env::set_var("AGY_FIXTURE_VERSION", "2");
        std::env::set_var("AGY_FIXTURE_MODE", "new");
    }
    assert_eq!(discover(&mut cache, false).models[0].id, "gemini-new-high");
    fs::remove_file(&agy).unwrap();
    fs::write(&agy, &ide).unwrap();
    fs::set_permissions(&agy, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        discover(&mut cache, false).models.len(),
        BUNDLED,
        "IDE replacement drops the live catalog"
    );
    assert!(!fs::read_to_string(&marker).unwrap().contains("ide"));

    // The user may explicitly trust a custom installer directory. Discovery uses
    // that exact native binary even when an IDE launcher wins the PATH lookup.
    let custom = temp.path().join("custom/bin");
    fs::create_dir_all(&custom).unwrap();
    install_native(&native, &custom.join("agy"));
    unsafe {
        std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", &custom);
        std::env::set_var("AGY_FIXTURE_VERSION", "3");
    }
    assert_eq!(discover(&mut cache, false).models[0].id, "gemini-new-high");
    assert!(!fs::read_to_string(&marker).unwrap().contains("ide"));

    let other_custom = temp.path().join("other/bin");
    fs::create_dir_all(&other_custom).unwrap();
    install_native(&native, &other_custom.join("agy"));
    unsafe {
        std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", &other_custom);
        std::env::set_var("AGY_FIXTURE_MODE", "live");
    }
    assert_eq!(
        discover(&mut cache, false).models[0].id,
        "gemini-live-high",
        "changing the trusted path invalidates a same-version catalog"
    );
    unsafe { std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", "relative/bin") };
    assert_eq!(discover(&mut cache, false).models.len(), BUNDLED);
    fs::write(other_custom.join("agy"), &ide).unwrap();
    unsafe { std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", &other_custom) };
    assert_eq!(discover(&mut cache, false).models.len(), BUNDLED);
    assert!(!fs::read_to_string(&marker).unwrap().contains("ide"));
    unsafe { std::env::remove_var("HOTSHEET_ANTIGRAVITY_CLI_DIR") };
    assert_eq!(discover(&mut cache, false).models.len(), BUNDLED);

    // HS2-1W3FKC: the Homebrew `antigravity-cli` cask links `<prefix>/bin/agy` to a wrapper
    // script that execs the cask's native binary. That exact layout is probed through the
    // wrapper; another cask's or an altered wrapper keeps the bundled catalog.
    let cask = |root: &str, name: &str, script_extra: &str| {
        let version = temp.path().join(format!("{root}/Caskroom/{name}/1.0,1"));
        let wrappers = version.join(".homebrew-command-wrappers");
        fs::create_dir_all(&wrappers).unwrap();
        let native_copy = version.join("antigravity");
        install_native(&native, &native_copy);
        let wrapper = wrappers.join("agy");
        fs::write(
            &wrapper,
            format!(
                "#!/bin/bash\nAGY_CLI_DISABLE_AUTO_UPDATE=\"true\" exec \"{}\"  \"$@\"\n{script_extra}",
                native_copy.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let bin = temp.path().join(format!("{root}/bin"));
        fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(&wrapper, bin.join("agy")).unwrap();
        bin
    };
    let brew_bin = cask("brew", "antigravity-cli", "");
    unsafe {
        std::env::set_var("PATH", &brew_bin);
        std::env::set_var("AGY_FIXTURE_VERSION", "4");
        std::env::set_var("AGY_FIXTURE_MODE", "live");
    }
    let launches = || {
        fs::read_to_string(&marker)
            .unwrap()
            .matches("models")
            .count()
    };
    let before = launches();
    assert_eq!(
        discover(&mut cache, false).models[0].id,
        "gemini-live-high",
        "the Homebrew cask's agy is probed"
    );
    assert_eq!(launches(), before + 1);
    let ide_line = format!("printf ide >> '{}'\n", marker.display());
    for bin in [
        cask("ide-cask", "antigravity", ""),
        cask("other-cask", "antigravity-cli-ide", ""),
        cask("altered", "antigravity-cli", &ide_line),
    ] {
        unsafe { std::env::set_var("PATH", &bin) };
        assert_eq!(discover(&mut cache, false).models.len(), BUNDLED);
    }
    assert_eq!(launches(), before + 1, "no other wrapper was run");
    assert!(!fs::read_to_string(&marker).unwrap().contains("ide"));

    if let Some(path) = previous_path {
        unsafe { std::env::set_var("PATH", path) };
    } else {
        unsafe { std::env::remove_var("PATH") };
    }
    if let Some(home) = previous_home {
        unsafe { std::env::set_var("HOME", home) };
    } else {
        unsafe { std::env::remove_var("HOME") };
    }
    if let Some(dir) = previous_trusted_dir {
        unsafe { std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", dir) };
    }
    for name in [
        "AGY_FIXTURE_MARKER",
        "AGY_FIXTURE_MODE",
        "AGY_FIXTURE_VERSION",
    ] {
        unsafe { std::env::remove_var(name) };
    }
}

#[cfg(windows)]
#[test]
fn trusted_windows_cli_bypasses_path_launcher_and_invalidates_cache() {
    use std::fs;
    use std::process::Command;

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("agy_fixture.rs");
    fs::write(
        &source,
        r#"
fn main() {
    use std::io::Write;
    let arg = std::env::args().nth(1).unwrap_or_default();
    let marker = std::env::var("AGY_FIXTURE_MARKER").unwrap();
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(marker).unwrap();
    writeln!(log, "{arg}").unwrap();
    match arg.as_str() {
        "--version" => println!("agy 1"),
        "models" => match std::env::var("AGY_FIXTURE_MODE").unwrap_or_default().as_str() {
            "new" => println!("gemini-new-high    Gemini New (High)"),
            _ => println!("gemini-live-high    Gemini Live (High)"),
        },
        _ => std::process::exit(2),
    }
}
"#,
    )
    .unwrap();
    let native = temp.path().join("native-agy.exe");
    assert!(
        Command::new("rustc")
            .arg("--edition=2024")
            .arg(&source)
            .arg("-o")
            .arg(&native)
            .status()
            .unwrap()
            .success()
    );

    let ide_dir = temp.path().join("ide");
    fs::create_dir(&ide_dir).unwrap();
    let ide_marker = temp.path().join("ide-launched");
    fs::write(
        ide_dir.join("agy.cmd"),
        format!("@echo off\r\necho ide>>\"{}\"\r\n", ide_marker.display()),
    )
    .unwrap();
    fs::write(ide_dir.join("agy.exe"), b"IDE launcher, not a native CLI").unwrap();
    let original_path = std::env::var_os("PATH");
    let original_trusted_dir = std::env::var_os("HOTSHEET_ANTIGRAVITY_CLI_DIR");
    let original_marker = std::env::var_os("AGY_FIXTURE_MARKER");
    let original_mode = std::env::var_os("AGY_FIXTURE_MODE");
    let mut path_entries = vec![ide_dir.clone()];
    if let Some(path) = &original_path {
        path_entries.extend(std::env::split_paths(path));
    }
    let path = std::env::join_paths(path_entries).unwrap();
    let marker = temp.path().join("native-launched");
    unsafe {
        std::env::set_var("PATH", path);
        std::env::remove_var("HOTSHEET_ANTIGRAVITY_CLI_DIR");
        // HS2-7W3D7V: this test probes fixture tools, so it opts back into probing.
        std::env::remove_var(hotsheet_aitools::AI_TOOL_PROBES_ENV);
        std::env::set_var("AGY_FIXTURE_MARKER", &marker);
        std::env::set_var("AGY_FIXTURE_MODE", "live");
    }
    let mut cache = hotsheet_aitools::ModelCatalogCache::default();
    let discover = |cache: &mut hotsheet_aitools::ModelCatalogCache| {
        hotsheet_aitools::discover_ai_tool_descriptors(&[], cache, false)
            .into_iter()
            .find(|tool| tool.id == "antigravity")
            .unwrap()
    };
    assert_eq!(discover(&mut cache).models.len(), BUNDLED);
    assert!(!marker.exists());
    assert!(!ide_marker.exists());

    let first = temp.path().join("first/bin");
    let second = temp.path().join("second/bin");
    for dir in [&first, &second] {
        fs::create_dir_all(dir).unwrap();
        install_native(&native, &dir.join("agy.exe"));
    }
    unsafe { std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", &first) };
    assert_eq!(discover(&mut cache).models[0].id, "gemini-live-high");
    unsafe {
        std::env::set_var("HOTSHEET_ANTIGRAVITY_CLI_DIR", &second);
        std::env::set_var("AGY_FIXTURE_MODE", "new");
    }
    assert_eq!(
        discover(&mut cache).models[0].id,
        "gemini-new-high",
        "changing the trusted path invalidates a same-version catalog"
    );
    assert_eq!(
        fs::read_to_string(&marker)
            .unwrap()
            .matches("models")
            .count(),
        2
    );
    assert!(!ide_marker.exists());

    for (name, previous) in [
        ("PATH", original_path),
        ("HOTSHEET_ANTIGRAVITY_CLI_DIR", original_trusted_dir),
        ("AGY_FIXTURE_MARKER", original_marker),
        ("AGY_FIXTURE_MODE", original_mode),
    ] {
        match previous {
            Some(value) => unsafe { std::env::set_var(name, value) },
            None => unsafe { std::env::remove_var(name) },
        }
    }
}
