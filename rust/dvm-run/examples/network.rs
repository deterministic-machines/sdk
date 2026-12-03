//! Where a sandbox may connect, and changing it as it runs. Needs dvm.run:
//! DVM_API_KEY.

use dvm_run::api::SandboxNetwork;

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;

    // docs:start allowlist
    let allow = vec!["pypi.org".to_owned(), "*.pythonhosted.org".to_owned()];
    let sandbox = client
        .create_sandbox("python:3.12")
        .network(SandboxNetwork::Allowlist { allow })
        .await?;
    sandbox
        .scope(async |sandbox| {
            let installed = sandbox.run(["pip", "install", "--quiet", "six"]).await?;
            println!("{}", installed.exit_code);

            sandbox.set_network(&SandboxNetwork::None).await?;
            let refused = sandbox
                .run([
                    "pip",
                    "download",
                    "--quiet",
                    "--no-deps",
                    "--dest",
                    "/tmp",
                    "idna",
                ])
                .await?;
            println!("{}", refused.exit_code);
            println!("{:?}", sandbox.spec().network());
            Ok(())
        })
        .await?;
    // docs:end allowlist

    // docs:start none
    let sandbox = client
        .create_sandbox("alpine:3.20")
        .network(SandboxNetwork::None)
        .await?;
    sandbox
        .scope(async |sandbox| {
            let fetched = sandbox
                .run("wget -q -T 5 -O /dev/null http://example.com")
                .await?;
            println!("{}", fetched.exit_code);
            Ok(())
        })
        .await?;
    // docs:end none
    Ok(())
}
