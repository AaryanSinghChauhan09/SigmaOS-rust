//! SigmaOS-rust — Rust toolchain manifest CLI.
//!
//! Commands:
//!   parse <rust-toolchain.toml>   show resolved manifest
//!   find <dir>                    locate nearest manifest upward
//!   validate <target-triple>      check target shape
//!   channel <stable|beta|nightly|X.Y[.Z]>   parse a channel
//!   components                    profile component sets

use sigmaos_rust::{find_manifest, validate_target, Channel, Profile, ToolchainManifest};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: rust parse <file> | find <dir> | validate <triple> | channel <name> | components");
        return ExitCode::from(2);
    }
    let fail = |e: String| {
        eprintln!("error: {e}");
        ExitCode::FAILURE
    };
    let need_arg = |i: usize| -> bool {
        if args.len() <= i {
            eprintln!("missing argument");
            return false;
        }
        true
    };
    match args[0].as_str() {
        "parse" if need_arg(1) => match ToolchainManifest::load(Path::new(&args[1])) {
            Ok(m) => {
                println!("channel={:?}", m.channel);
                println!("profile={:?}", m.profile);
                println!("targets={:?}", m.targets);
                println!("components={:?}", m.resolved_components());
                println!("install={}", m.install_name());
                ExitCode::SUCCESS
            }
            Err(e) => fail(e.to_string()),
        },
        "find" if need_arg(1) => match find_manifest(Path::new(&args[1])) {
            Some(p) => {
                println!("{}", p.display());
                ExitCode::SUCCESS
            }
            None => fail("no rust-toolchain manifest found".into()),
        },
        "validate" if need_arg(1) => match validate_target(&args[1]) {
            Ok(()) => {
                println!("{}: valid", args[1]);
                ExitCode::SUCCESS
            }
            Err(e) => fail(e.to_string()),
        },
        "channel" if need_arg(1) => match Channel::parse(&args[1]) {
            Ok(c) => {
                println!("{:?} -> {}", c, c.dir_name());
                ExitCode::SUCCESS
            }
            Err(e) => fail(e.to_string()),
        },
        "components" => {
            for p in [Profile::Minimal, Profile::Default, Profile::Complete] {
                println!("{:?}: {:?}", p, p.components());
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("unknown command: {}", args[0]);
            ExitCode::from(2)
        }
    }
}
