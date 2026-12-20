//! HS2-KQ8NEP: `cert issue|renew|export --p12 <file>`: a device certificate written as one
//! password-protected PKCS#12 package, beside the `--bundle` pairing bundle.
//!
//! The passphrase comes from `--password-file` or `--password-stdin`, never from the command
//! line; without either, a generated passphrase is printed once in the JSON answer and saved
//! nowhere. Every input is checked before a certificate is issued or a renewal is exported, so a
//! refused call consumes nothing. Export and renewal share the one-time export rule with
//! `--bundle` and App Settings → Devices → Download Renewal (HS2-6GZ1XX).

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hotsheet_sync::secret::SecretString;

/// The `.p12` output and its passphrase source, shared by `cert issue`, `renew` and `export`.
#[derive(clap::Args, Debug, Clone, Default)]
pub(crate) struct P12Args {
    /// Write a password-protected PKCS#12 package (device certificate, private key and project
    /// CA) to this new file, for a phone, Keychain Access or a browser certificate store.
    /// Without --password-file or --password-stdin a passphrase is generated and printed once.
    #[arg(long, value_name = "FILE", conflicts_with = "bundle")]
    pub(crate) p12: Option<PathBuf>,
    /// Read the .p12 passphrase (at least 12 characters) from this file; one trailing newline
    /// is ignored.
    #[arg(
        long,
        value_name = "FILE",
        requires = "p12",
        conflicts_with = "password_stdin"
    )]
    pub(crate) password_file: Option<PathBuf>,
    /// Read the .p12 passphrase (at least 12 characters) from standard input; one trailing
    /// newline is ignored.
    #[arg(long, requires = "p12")]
    pub(crate) password_stdin: bool,
}

/// The largest passphrase input read from a file or standard input.
const MAX_PASSWORD_INPUT: u64 = 8 * 1024;

/// A checked passphrase and whether Hot Sheet generated it (and so must print it once).
pub(crate) struct Passphrase {
    value: SecretString,
    generated: bool,
}

/// A `.p12` request whose file and passphrase were checked before anything changes.
pub(crate) struct P12Target {
    file: PathBuf,
    passphrase: Passphrase,
}

impl P12Args {
    /// Check the output file and read or generate the passphrase. Returns `None` without `--p12`.
    pub(crate) fn prepare(&self) -> Result<Option<P12Target>> {
        let Some(file) = &self.p12 else {
            return Ok(None);
        };
        if file == Path::new("-") {
            bail!(
                "--p12 needs a file name: a PKCS#12 package is binary and is never written to stdout"
            );
        }
        if file.exists() {
            bail!(
                "{} already exists; choose a new .p12 file (it would hold a private key)",
                file.display()
            );
        }
        let passphrase = if let Some(path) = &self.password_file {
            let file = std::fs::File::open(path)
                .with_context(|| format!("could not read {}", path.display()))?;
            chosen(read_bounded(file)?)?
        } else if self.password_stdin {
            chosen(read_bounded(std::io::stdin().lock())?)?
        } else {
            Passphrase {
                value: hotsheet_tls::generate_passphrase()?,
                generated: true,
            }
        };
        Ok(Some(P12Target {
            file: file.clone(),
            passphrase,
        }))
    }
}

fn read_bounded(reader: impl Read) -> Result<String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_PASSWORD_INPUT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PASSWORD_INPUT {
        bail!("the .p12 passphrase input is larger than {MAX_PASSWORD_INPUT} bytes");
    }
    String::from_utf8(bytes).context("the .p12 passphrase is not UTF-8 text")
}

/// A person's passphrase: one trailing newline (`\n` or `\r\n`) dropped, then checked.
fn chosen(mut text: String) -> Result<Passphrase> {
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    hotsheet_tls::check_password(&text)?;
    Ok(Passphrase {
        value: text.into(),
        generated: false,
    })
}

/// Package `device` into the checked target and print what was written. `role` is reported for
/// a fresh issue; `renewal` names the renewal file and its next steps.
pub(crate) fn write_package(
    device: &hotsheet_tls::DeviceCert,
    target: P12Target,
    renewal: bool,
    role: Option<hotsheet_tls::DeviceRole>,
) -> Result<()> {
    let p12 = hotsheet_tls::package_device(device, target.passphrase.value.expose())?;
    super::server::write_private_new(&target.file, &p12)?;
    let next = if renewal {
        "copy the .p12 file privately to the device and import it with the passphrase (iPhone or iPad: open it and install the profile in Settings; Mac: open it in Keychain Access; Firefox: Settings → Certificates → Your Certificates → Import; Chrome: the system certificate store), then delete the file; its first connection retires the old certificate"
    } else {
        "copy the .p12 file privately to the device and import it with the passphrase (iPhone or iPad: open it and install the profile in Settings; Mac: open it in Keychain Access; Firefox: Settings → Certificates → Your Certificates → Import; Chrome: the system certificate store), then delete the file"
    };
    let mut answer = serde_json::json!({
        "device": device.name,
        "fingerprint": device.fingerprint,
        "p12": target.file,
        "friendly_name": device.name,
        "algorithm": hotsheet_tls::P12_ALGORITHM,
        "passphrase_generated": target.passphrase.generated,
        "next": next,
    });
    if !renewal {
        answer["role"] = serde_json::to_value(role)?;
    }
    if target.passphrase.generated {
        // Printed here once and saved nowhere; a chosen passphrase is never echoed.
        answer["passphrase"] = target.passphrase.value.expose().into();
        eprintln!(
            "Generated the passphrase for {}: it is the \"passphrase\" field below, printed only this once and saved nowhere. Store it now, and give it to the device's owner separately from the file.",
            target.file.display()
        );
    }
    println!("{}", serde_json::to_string_pretty(&answer)?);
    Ok(())
}

/// `cert export <name> --p12`: the approved renewal's one-time export, as a `.p12`.
pub(crate) fn export_renewal(
    paths: &hotsheet_tls::Paths,
    name: &str,
    target: P12Target,
    now: i64,
) -> Result<()> {
    let device = hotsheet_tls::export_renewal(paths, name, now)?;
    write_package(&device, target, true, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_kq8nep_one_trailing_newline_is_dropped_and_the_rest_is_checked() {
        assert_eq!(
            chosen("twelve chars\n".into()).unwrap().value.expose(),
            "twelve chars"
        );
        assert_eq!(
            chosen("twelve chars\r\n".into()).unwrap().value.expose(),
            "twelve chars"
        );
        // Only one newline: a second is a control character in the passphrase.
        assert!(chosen("twelve chars\n\n".into()).is_err());
        assert!(chosen("short\n".into()).is_err());
        assert!(chosen(String::new()).is_err());
        assert!(!chosen("twelve chars".into()).unwrap().generated);
    }

    #[test]
    fn hs2_kq8nep_passphrase_input_is_bounded() {
        let big = vec![b'a'; MAX_PASSWORD_INPUT as usize + 1];
        assert!(read_bounded(big.as_slice()).is_err());
        assert!(read_bounded(&[0xff, 0xfe][..]).is_err());
        assert_eq!(read_bounded(&b"abc"[..]).unwrap(), "abc");
    }

    #[test]
    fn hs2_kq8nep_stdout_and_existing_files_are_refused_before_anything_changes() {
        let dir = tempfile::tempdir().unwrap();
        let args = |p12: PathBuf| P12Args {
            p12: Some(p12),
            ..P12Args::default()
        };
        assert!(
            args(PathBuf::from("-"))
                .prepare()
                .err()
                .unwrap()
                .to_string()
                .contains("never written to stdout")
        );
        let existing = dir.path().join("taken.p12");
        std::fs::write(&existing, b"").unwrap();
        assert!(
            args(existing)
                .prepare()
                .err()
                .unwrap()
                .to_string()
                .contains("already exists")
        );
        assert!(P12Args::default().prepare().unwrap().is_none());
        let fresh = args(dir.path().join("fresh.p12"))
            .prepare()
            .unwrap()
            .unwrap();
        assert!(fresh.passphrase.generated);
        hotsheet_tls::check_password(fresh.passphrase.value.expose()).unwrap();
    }
}
