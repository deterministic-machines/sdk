//! Commands and files in a session. Needs dvm.run: DVM_API_KEY.

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;
    let sandbox = client.create_sandbox("python:3.12").await?;
    sandbox
        .scope(async |sandbox| {
            // docs:start run
            let result = sandbox
                .run(r#"echo "$GREETING from $(pwd) as $(whoami)"; cat"#)
                .env("GREETING", "hello")
                .cwd("/tmp")
                .user("nobody")
                .stdin(b"and this came in on stdin\n")
                .await?;
            println!("{}", result.exit_code);
            print!("{}", String::from_utf8_lossy(&result.stdout));
            // docs:end run

            // docs:start start
            let cat = sandbox.start(["cat"]).await?;
            cat.write_stdin(b"one ").await?;
            cat.write_stdin(b"two\n").await?;
            cat.close_stdin().await?;
            println!("{:?}", String::from_utf8_lossy(&cat.wait().await?.stdout));

            let sleeper = sandbox.start(["sleep", "600"]).await?;
            sleeper.signal(15).await?;
            println!("{}", sleeper.wait().await?.exit_code);
            // docs:end start

            // docs:start files
            sandbox
                .write_file("/tmp/hello.sh", b"#!/bin/sh\necho hello from a file\n")
                .mode(0o755)
                .await?;
            let hello = sandbox.run(["/tmp/hello.sh"]).await?;
            println!("{:?}", String::from_utf8_lossy(&hello.stdout));
            let release = sandbox.read_file("/etc/os-release").await?;
            println!(
                "{}",
                String::from_utf8_lossy(&release)
                    .lines()
                    .next()
                    .unwrap_or("")
            );
            // docs:end files

            // docs:start stop
            sandbox.stop().await?;
            println!("{}", sandbox.state().await?.kind());
            let script = sandbox.seek_end().await?.read_file("/tmp/hello.sh").await?;
            print!("{}", String::from_utf8_lossy(&script));
            // docs:end stop
            Ok(())
        })
        .await
}
