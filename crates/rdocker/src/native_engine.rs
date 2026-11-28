use std::ffi::OsString;

mod build;
mod client;
mod commands;
mod compose;

pub fn run(args: &[OsString]) -> Result<u8, String> {
    if args.is_empty() || ["--help", "-h", "help"].iter().any(|flag| args == [*flag]) {
        println!(
            "Usage: rdocker <COMMAND> [ARGS...]\nCommands: version, info, container, image, build, compose"
        );
        return Ok(0);
    }
    if args[0] == "compose" {
        if matches!(
            text_args(&args[1..])?.as_slice(),
            ["version"] | ["version", "--short"]
        ) {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return Ok(0);
        }
        let (options, args) = crate::native_compose::split_options(&args[1..])
            .ok_or("invalid Compose options or missing subcommand")?;
        let command = compose::Command::parse(&text_args(args)?)?;
        let request = crate::native_compose::load_request(options)?;
        let project =
            rdocker_compose::load_execution_project(&request).map_err(|error| error.to_string())?;
        let operation = command.prepare(project)?;
        return block_on(async {
            let engine = client::Client::connect(&crate::backend())?;
            operation.execute(&engine).await
        });
    }
    let args = text_args(args)?;
    let engine = client::Client::connect(&crate::backend())?;
    block_on(commands::run(&engine, &args))
}

fn text_args(args: &[OsString]) -> Result<Vec<&str>, String> {
    args.iter()
        .map(|arg| {
            arg.to_str()
                .ok_or_else(|| "arguments must be valid UTF-8".into())
        })
        .collect()
}

fn block_on(future: impl Future<Output = Result<u8, String>>) -> Result<u8, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(future)
}
