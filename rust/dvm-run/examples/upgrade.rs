//! A machine's files on a newer dvm release, when dvm.run offers one.
//! Needs dvm.run: DVM_API_KEY.

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;
    let machine = client.create_sandbox("alpine:3.20").await?;
    machine
        .scope(async |machine| {
            // docs:start upgrade
            machine
                .run("mkdir -p /srv && echo kept > /srv/notes")
                .await?;
            let Some(release) = machine.boots().await?.upgrade_to else {
                println!("no newer release is offered");
                return Ok(());
            };
            let upgraded = machine.upgrade(&release).await?;
            upgraded
                .scope(async |upgraded| {
                    let notes = upgraded.read_file("/srv/notes").await?;
                    print!("{}", String::from_utf8_lossy(&notes));
                    Ok(())
                })
                .await
            // docs:end upgrade
        })
        .await
}
