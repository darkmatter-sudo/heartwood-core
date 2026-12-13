//! `heartwood-core`: the `heartwood` binary's library, a relay's and a forger's process.
//!
//! - [`commands`]: the command tree, one module per family (`relay`, `forger`, `network`,
//!   `devnet`, the hidden `supervise`).
//! - [`config`]: both roles' configuration, read before anything starts; [`options`]: the
//!   components' options the relay reads itself.
//! - [`app`]: the relay's composition root ([`app::relay`]), the forger's ([`app::forger`]) and
//!   the core role's ([`app::core`]), with the node's wire ([`app::transport`]), its chain as the
//!   client reads it ([`app::chain`]), the services the server reads ([`app::services`]), the
//!   rounds ([`app::rounds`]), the network's files ([`app::network`]) and the precautions of a
//!   process that holds a seed ([`app::hardening`]).
//! - [`doctor_view`]: the node as `heartwood doctor` reads it, through the node's own loaders.
//! - [`lock`]: the process lock of each role.
//! - [`signals`]: the signals and the graceful shutdown.
//! - `harness` (feature `difftest`): the harness's digest and block files, its network-state
//!   record and its seed.
//!
//! Features: `devnet` (off by default; the devnet tooling builds with it) adds the `devnet` commands and a devnet node's addressing.
//! `difftest` adds the harness's flags of `relay run` (a digest line per state change, the applied
//! blocks' bytes, and one seed that skips the address rules) and its directory variable, test
//! seams that only the harness's builds enable; a release build never has them.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod app;
pub mod commands;
pub mod config;
pub mod doctor_view;
#[cfg(feature = "difftest")]
pub mod harness;
pub mod lock;
pub mod markers;
pub mod options;
pub mod seed_refresh;
mod selftest;
#[cfg(feature = "difftest")]
mod selftest_seams;
pub mod signals;
pub mod unlock;
pub mod update_fetch;

pub use self::selftest::install_abort_hook;

use std::process::ExitCode;

/// The version a Heartwood node reports: the plain crate version, the one the supervisor records
/// ([`heartwood_cli::supervisor::VERSION`]). The nodes of `v0.1.0-testnet.1` reported
/// `4.3.1-heartwood.<crate version>` ([`heartwood_kernel::utils::release`]).
pub const VERSION: &str = heartwood_cli::supervisor::VERSION;

/// The release this binary was built as (`v0.1.0-testnet.3`), stamped by the release build through
/// the `HEARTWOOD_RELEASE` variable; `None` for a binary built without it (by hand, or a release up
/// to `v0.1.0-testnet.2`). It is shown by `version --verbose` and read by `update`, and it never
/// reaches [`VERSION`], the peer hello or the version gate.
pub const RELEASE: Option<&str> = match option_env!("HEARTWOOD_RELEASE") {
    Some(stamp) if !stamp.is_empty() => Some(stamp),
    _ => None,
};

/// The forger's signed version text and the corresponding optional status label.
fn announcement() -> (String, Option<&'static str>) {
    use heartwood_p2p_wire::attestation::MAX_VERSION_LEN;
    heartwood_pool::validator_versions::announcement(VERSION, RELEASE, MAX_VERSION_LEN)
}

/// The exit status of a command's `result`: 0, or 1 with the error printed.
pub fn exit<E: std::fmt::Display>(result: Result<(), E>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

/// An error that says what status the process exits with.
pub trait Exit {
    /// The exit status: 1 for an ordinary failure, 70 for a conservation violation.
    fn status(&self) -> u8;
}

/// The exit status of a role's `result`: 0, or the error's own status with the error printed.
pub fn exit_with_status<E: std::fmt::Display + Exit>(result: Result<(), E>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(error.status())
        }
    }
}

#[cfg(test)]
mod version_tests {
    use super::VERSION;
    use heartwood_p2p_wire::attestation::MAX_VERSION_LEN;
    use heartwood_pool::VersionEntry;
    use heartwood_pool::validator_versions::announcement;

    #[test]
    fn the_build_stamp_is_separate_from_the_peer_version() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        let (signed, label) = super::announcement();
        assert_eq!(label, super::RELEASE.filter(|_| signed != VERSION));
        let entry = VersionEntry {
            validator: [1; 32],
            round: 7,
            version: signed,
        };
        assert_eq!(entry.announced_version(), (VERSION, label));
        assert!(heartwood_p2p_wire::attestation::version_is_valid(
            entry.version.as_bytes()
        ));
    }

    #[test]
    fn signed_release_labels_round_trip_at_the_wire_limit_without_truncation() {
        let base = "0.1.0";
        let longest = "v0.1.0-abcdefghijklmnop";
        for tag in ["0.1.0-testnet.7", "v0.1.0-testnet.7", "v0.1.0", longest] {
            let (version, release) = announcement(base, Some(tag), MAX_VERSION_LEN);
            assert_eq!(version, format!("{base}+hw.{tag}"));
            assert_eq!(release, Some(tag));
            if tag == longest {
                assert_eq!(version.len(), MAX_VERSION_LEN);
            }
            let entry = VersionEntry {
                validator: [1; 32],
                round: 7,
                version,
            };
            assert_eq!(entry.announced_version(), (base, release));
        }
        for tag in [None, Some("v0.1.0-abcdefghijklmnopq")] {
            assert_eq!(
                announcement(base, tag, MAX_VERSION_LEN),
                (base.into(), None)
            );
        }
        assert_eq!(
            announcement("10.1.0", Some(longest), MAX_VERSION_LEN),
            ("10.1.0".into(), None)
        );
    }

    #[test]
    fn invalid_stamps_are_omitted_and_unknown_attested_text_stays_opaque() {
        for tag in [
            "",
            "v",
            "1.2",
            "v1..3",
            "v1.2.3-",
            "1.2.3-rc..1",
            "1.2.3-/",
            "1.2.3-rc+1",
            "1.2.3-a_b",
            "1.2.3-a b",
            "1.2.3-<b>",
            "1.2.3-é",
            "1.2.3-rc\n",
        ] {
            assert_eq!(
                announcement("0.1.0", Some(tag), MAX_VERSION_LEN),
                ("0.1.0".into(), None)
            );
            let entry = VersionEntry {
                validator: [1; 32],
                round: 7,
                version: format!("0.1.0+hw.{tag}"),
            };
            assert_eq!(entry.announced_version(), (entry.version.as_str(), None));
        }
        for version in [
            "0.1.0",
            "4.3.1-heartwood.0.1.0",
            "0.1.0+other",
            "old+hw.v0.1.0",
        ] {
            let entry = VersionEntry {
                validator: [1; 32],
                round: 7,
                version: version.into(),
            };
            assert_eq!(entry.announced_version(), (version, None));
        }
    }

    #[test]
    fn the_version_fits_the_hellos_version_field_and_is_printable_ascii() {
        use heartwood_p2p_wire::hello::MAX_VERSION_LEN;
        assert!(
            (1..=MAX_VERSION_LEN).contains(&VERSION.len()),
            "{VERSION} is {} bytes; the hello holds 1 to {MAX_VERSION_LEN}",
            VERSION.len()
        );
        assert!(VERSION.bytes().all(|byte| (0x20..=0x7e).contains(&byte)));
    }
}
