//! Device discovery and offline preflight. The editor tracks physical submissions.
use peelwell::{Project, device, printers};
use std::io::Write;
use std::process::ExitCode;

fn print_help() {
    println!(
        "peelwell-device adapter\npeelwell-device scan [--usb] [--brother | --phomemo --experimental]\npeelwell-device models [--markdown]\npeelwell-device verify <printer-id> [--details [--probe-unknown-usb]] [--experimental]\n  --probe-unknown-usb sends identification commands to the named CDC serial device even if its USB maker is unknown.\npeelwell-device check <project-file> <approval-id> [--experimental]"
    );
}

fn experimental_option(arg: Option<&std::ffi::OsString>) -> bool {
    match arg {
        None => false,
        Some(flag) if flag == "--experimental" => true,
        Some(flag) => peelwell::cli::unknown_argument(flag),
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|v| v.to_str()) {
        Some("adapter") if args.len() == 1 => {
            println!("{:?}", device::adapter_status());
            Ok(())
        }
        Some("scan") => {
            let (mut usb, mut vendor, mut experimental) = (false, printers::Vendor::Niimbot, false);
            for flag in &args[1..] {
                match flag.to_str() {
                    Some("--usb") => usb = true,
                    Some("--phomemo") => vendor = printers::Vendor::Phomemo,
                    Some("--brother") => vendor = printers::Vendor::Brother,
                    Some("--experimental") => experimental = true,
                    _ => peelwell::cli::unknown_argument(flag),
                }
            }
            let devices =
                device::discover(vendor, usb, experimental, None).map_err(|e| e.detail)?;
            if devices.is_empty() {
                println!("No matching printers found.");
            }
            for p in devices {
                println!(
                    "{}\t{}\t{}\t{}",
                    p.id,
                    p.name,
                    p.model
                        .and_then(printers::named)
                        .map_or("unknown model", |m| m.tier_words()),
                    p.rssi.map_or("-".into(), |r| format!("{r} dBm"))
                );
            }
            Ok(())
        }
        Some("models") if args.len() <= 2 => {
            let text = match args.get(1) {
                Some(flag) if flag == "--markdown" => printers::compatibility_document(),
                Some(flag) => peelwell::cli::unknown_argument(flag),
                None => printers::all()
                    .iter()
                    .map(|m| {
                        if m.has_geometry() {
                            format!(
                                "{}\t{} dpi\t{} dots\t{}\n",
                                m.name,
                                m.dpi,
                                m.head_dots,
                                m.tier_words()
                            )
                        } else {
                            format!("{}\tunknown\tunknown\t{}\n", m.name, m.tier_words())
                        }
                    })
                    .collect(),
            };
            // A closed pipe (`| head`) is the reader's choice, not an error.
            match std::io::stdout().lock().write_all(text.as_bytes()) {
                Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.to_string()),
                _ => Ok(()),
            }
        }
        // Connects, reads the printer's identity and disconnects. Nothing is printed or fed.
        Some("verify") if (2..=5).contains(&args.len()) => {
            peelwell::cli::positional(&args[1..2]);
            let id = args[1].to_str().ok_or("Printer ID must be text.")?;
            let mut experimental = false;
            let mut details = false;
            let mut probe_unknown = false;
            for flag in &args[2..] {
                match flag.to_str() {
                    Some("--experimental") if !experimental => experimental = true,
                    Some("--details") if !details => details = true,
                    Some("--probe-unknown-usb") if !probe_unknown => probe_unknown = true,
                    _ => peelwell::cli::unknown_argument(flag),
                }
            }
            if probe_unknown && !details {
                return Err("Use --details with --probe-unknown-usb.".into());
            }
            if details {
                let report = if probe_unknown {
                    device::probe_unknown_usb_details(id)
                } else {
                    device::verify_details(id)
                }
                .map_err(|e| e.detail)?;
                return std::io::stdout()
                    .lock()
                    .write_all(report.as_bytes())
                    .map_err(|e| e.to_string());
            }
            let v = device::verify(id, 2, experimental)
                .map_err(|e| format!("{:?}: {}", e.problem, e.detail))?;
            if let Some(warning) = &v.connection_warning {
                eprintln!("{warning}");
            }
            println!("{v:?}");
            Ok(())
        }
        Some("check") if (3..=4).contains(&args.len()) => {
            peelwell::cli::positional(&args[1..3]);
            let experimental = experimental_option(args.get(3));
            let project = Project::load(&args[1])?;
            let id: u64 = args[2]
                .to_str()
                .and_then(|s| s.parse().ok())
                .ok_or("Approval ID must be a positive integer.")?;
            let approval = project
                .approvals
                .iter()
                .find(|a| a.id == id)
                .ok_or("Approval ID not found.")?;
            let job = approval.job(1, None, Default::default(), experimental)?;
            device::ready(&project, approval, project.is_current(approval), 1)
                .map_err(|reason| reason.to_string())?;
            device::validate(&job)?;
            let model = job.model;
            println!(
                "Approval {}: {} × {} dots at {} dpi, suitable for the {} on {} in {}. {} of {} copies confirmed.",
                approval.id,
                approval.mask.width,
                approval.mask.height,
                approval.mask.dpi,
                printers::display_name(model.name),
                approval.media().name().to_lowercase(),
                approval.print_mode.name(),
                approval.confirmed,
                approval.quantity
            );
            Ok(())
        }
        None => {
            print_help();
            Ok(())
        }
        _ => {
            peelwell::cli::positional(&args);
            Err("Use 'peelwell-device adapter', 'scan', 'models', 'verify <printer-id>' or 'check <project-file> <approval-id>'.".into())
        }
    }
}

fn main() -> ExitCode {
    if peelwell::cli::print_information("peelwell-device", std::env::args_os().nth(1), print_help) {
        return ExitCode::SUCCESS;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
