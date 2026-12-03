//! What a refusal is, as the SDK returns it. Needs dvm.run: DVM_API_KEY.

use dvm_run::Error;

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;
    // docs:start errors
    let made = client
        .create_sandbox("alpine:3.20")
        .command(["true"])
        .cpus(64)
        .await;
    match made {
        Ok(sandbox) => match sandbox.wait().await {
            Err(Error::SandboxFailed { reason, .. }) => println!("dvm ended it: {reason}"),
            waited => println!("{:?}", waited?),
        },
        Err(Error::InvalidRequest { reason }) => println!("400 {reason}"),
        Err(Error::Refused {
            status: 402,
            reason,
        }) => println!("out of credit: {reason}"),
        Err(Error::Refused {
            status: 403,
            reason,
        }) => println!("not let in yet: {reason}"),
        Err(error) => return Err(error),
    }
    // docs:end errors
    Ok(())
}
