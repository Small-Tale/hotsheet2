use std::process::ExitCode;

use hotsheet_extsync::plugin_dispatch::{FirstPartySource, run_first_party_source};

fn main() -> ExitCode {
    run_first_party_source(FirstPartySource::GitLab)
}
