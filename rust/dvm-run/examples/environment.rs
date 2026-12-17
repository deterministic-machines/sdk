//! Variables for every process, for one command, and a secret. Needs
//! dvm.run: DVM_API_KEY.

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;

    // docs:start environment
    let sandbox = client
        .create_sandbox("alpine:3.20")
        .env("STAGE", "test")
        .env("LOG_LEVEL", "debug")
        .await?;
    sandbox
        .scope(async |sandbox| {
            let both = sandbox.run(r#"echo "$STAGE $LOG_LEVEL""#).await?;
            print!("{}", String::from_utf8_lossy(&both.stdout));
            let one = sandbox
                .run(r#"echo "$STAGE""#)
                .env("STAGE", "override")
                .await?;
            print!("{}", String::from_utf8_lossy(&one.stdout));
            let next = sandbox.run(r#"echo "$STAGE""#).await?;
            assert_eq!(next.stdout, b"test\n");
            Ok(())
        })
        .await?;
    // docs:end environment

    // docs:start secret
    let token = std::env::var("EXAMPLE_TOKEN").unwrap_or_else(|_| "not-a-real-token".to_owned());
    let sandbox = client.create_sandbox("alpine:3.20").await?;
    sandbox
        .scope(async |sandbox| {
            let result = sandbox
                .run(r#"test -n "$TOKEN" && echo has a token"#)
                .env("TOKEN", token)
                .await?;
            print!("{}", String::from_utf8_lossy(&result.stdout));
            Ok(())
        })
        .await?;
    // docs:end secret
    Ok(())
}
