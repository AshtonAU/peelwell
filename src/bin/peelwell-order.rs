use peelwell::{Project, batch};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "peelwell-order import PROJECT INPUT.csv OUTPUT.peelwell\n\
peelwell-order export PROJECT OUTPUT.csv\n\
peelwell-order proof PROJECT OUTPUT.html|OUTPUT.pdf\n\
peelwell-order approved-proof PROJECT OUTPUT.html|OUTPUT.pdf\n\
peelwell-order template OUTPUT.csv";

fn same_file(input: &Path, output: &Path) -> bool {
    input == output
        || input
            .canonicalize()
            .ok()
            .zip(output.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
}

fn different_output(input: &Path, output: &Path) -> Result<(), String> {
    if same_file(input, output) {
        return Err(
            "The output would overwrite an input file. Choose a different output path.".into(),
        );
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    peelwell::cli::positional(&args);
    let Some((command, params)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let command = command.to_str().unwrap_or("");
    match (command, params) {
        ("template", [output]) => batch::write_csv_template(Path::new(output))?,
        ("import", [source, input, output]) => {
            let (source, input, output) = (Path::new(source), Path::new(input), Path::new(output));
            different_output(input, output)?;
            let mut project = Project::load(source)?;
            let count = batch::import_csv(&mut project, input)?;
            if !same_file(source, output) {
                let original = project.identity.as_ref().map(|i| i.id.clone());
                project.fork_identity(original);
            }
            project.save(output)?;
            println!("Appended {count} variants to {}.", output.display());
        }
        ("export" | "proof" | "approved-proof", [source, output]) => {
            let (source, output) = (Path::new(source), Path::new(output));
            peelwell::dirs::guard_export(output, Some(source)).map_err(|e| e.to_string())?;
            let project = Project::load(source)?;
            match command {
                "export" => batch::export_csv(&project, output)?,
                "proof" => batch::export_proof(&project, output)?,
                _ => batch::export_approvals(&project, output)?,
            }
            println!("Saved {}.", output.display());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    if peelwell::cli::print_information("peelwell-order", std::env::args_os().nth(1), || {
        println!("{USAGE}")
    }) {
        return ExitCode::SUCCESS;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
