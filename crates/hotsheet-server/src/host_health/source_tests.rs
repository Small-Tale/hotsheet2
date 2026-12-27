//! Windows sampler tool launches (HS2-31MEVY).

/// HS2-31MEVY: a sampler tool runs in the temporary directory, so a probe that outlives a stopped
/// server never keeps the server's working directory (its project) from being removed.
#[test]
fn hs2_31mevy_sampler_tools_run_in_the_temporary_directory() {
    let reported =
        super::run("cmd.exe", &["/d", "/c", "cd"]).expect("cmd.exe reports its directory");
    let normalize = |path: &str| path.trim().trim_end_matches('\\').to_lowercase();
    let temporary = normalize(&std::env::temp_dir().to_string_lossy());
    assert_eq!(normalize(&reported), temporary);
    let own = std::env::current_dir().expect("the test has a working directory");
    assert_ne!(normalize(&own.to_string_lossy()), temporary);
}
