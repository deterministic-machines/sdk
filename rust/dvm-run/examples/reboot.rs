//! A machine's files across a reboot. Needs dvm.run: DVM_API_KEY.

#[tokio::main]
async fn main() -> dvm_run::Result<()> {
    let client = dvm_run::Client::from_env()?;
    let first = client.create_sandbox("alpine:3.20").await?;
    first
        .scope(async |first| {
            // docs:start reboot
            first.run("mkdir -p /srv && echo kept > /srv/notes").await?;
            let rebooted = first.reboot().await?;
            rebooted
                .scope(async |rebooted| {
                    let notes = rebooted.read_file("/srv/notes").await?;
                    print!("{}", String::from_utf8_lossy(&notes));
                    println!("{}", first.state().await?.kind());

                    let machine = rebooted.boots().await?;
                    println!(
                        "{} {} {}",
                        machine.machine == first.id(),
                        machine.current == rebooted.id(),
                        machine.boots.len()
                    );
                    Ok(())
                })
                .await
            // docs:end reboot
        })
        .await
}
