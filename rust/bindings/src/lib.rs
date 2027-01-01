//! The same method list is compiled twice. Records cross as JSON, large byte
//! buffers and live Rust handles cross directly.

use dvm_run::{self as sdk, Error, Result, api::*};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::Mutex;

#[cfg(target_arch = "wasm32")]
#[macro_use]
mod wasm;
#[cfg(not(target_arch = "wasm32"))]
#[macro_use]
mod python;

fn decode<T: DeserializeOwned>(args: &str) -> Result<T> {
    serde_json::from_str(args).map_err(|e| Error::InvalidRequest {
        reason: e.to_string(),
    })
}

fn failure(error: Error) -> String {
    use Error::*;
    let refused = |status: u16, reason: String| json!({"status":status,"message":reason});
    let details = match error {
        InvalidRequest { reason } => refused(400, reason),
        Authentication { reason } => refused(401, reason),
        NotFound { reason } => refused(404, reason),
        Conflict { reason } => refused(409, reason),
        Refused { status, reason } => refused(status, reason),
        File { status, refusal } => {
            json!({"status":status,"message":refusal.message,"file_error":refusal.file_error})
        }
        Stop { status, refusal } => {
            json!({"status":status,"message":refusal.message,"stop_error":refusal.stop_error})
        }
        SandboxEnded { sandbox, state } => json!({"sandbox":sandbox,"state":state}),
        SandboxFailed { sandbox, reason } => {
            json!({"sandbox":sandbox,"state":RunState::Failed{reason}})
        }
        Network { context, .. } => json!({"network":true,"message":context}),
        _ => json!({"message":error.to_string()}),
    };
    details.to_string()
}

enum Reply {
    Json(String),
    Bytes(Vec<u8>),
    Frame(String, Vec<u8>),
    Output(Option<i32>, Vec<u8>, Vec<u8>),
    Sandbox(Box<sdk::Sandbox>),
    Branches(Vec<sdk::Branch>),
    Service(sdk::Service),
    Command(sdk::Command),
    Point(Box<sdk::SandboxPoint>),
    Events(sdk::Events),
    Input(sdk::Input),
}

fn json(value: impl Serialize) -> Result<Reply> {
    serde_json::to_string(&value)
        .map(Reply::Json)
        .map_err(|e| Error::Unexpected(e.to_string()))
}

fn frame<T: Serialize>(frame: Frame<T>) -> Result<Reply> {
    Ok(Reply::Frame(
        serde_json::to_string(&frame.header).map_err(|e| Error::Unexpected(e.to_string()))?,
        frame.payload,
    ))
}

fn watches(items: Vec<Value>) -> Result<Vec<WatchPoint>> {
    items
        .into_iter()
        .map(|item| {
            let watch = match item.as_str() {
                Some(text) => match text.strip_prefix("syscall:") {
                    Some(name) => json!({"kind":"named_syscall","name":name}),
                    None => json!({"kind":text.replace('-',"_")}),
                },
                None => item,
            };
            serde_json::from_value(watch).map_err(|e| Error::InvalidRequest {
                reason: format!("invalid watch point: {e}"),
            })
        })
        .collect()
}

/// A branch, until `ready` or `stop` takes it.
pub struct PendingBranch {
    id: SandboxId,
    branch: std::sync::Mutex<Option<sdk::Branch>>,
}

impl From<sdk::Branch> for PendingBranch {
    fn from(branch: sdk::Branch) -> Self {
        Self {
            id: branch.id(),
            branch: std::sync::Mutex::new(Some(branch)),
        }
    }
}

impl PendingBranch {
    fn take(&self) -> Option<sdk::Branch> {
        self.branch.lock().unwrap().take()
    }

    fn taken(&self) -> Error {
        Error::Conflict {
            reason: format!("ready() or stop() already took branch {}", self.id),
        }
    }
}

fn client(url: String, key: Option<String>) -> sdk::Client {
    match key {
        Some(key) => sdk::Client::new(url, key),
        None => sdk::Client::anonymous(url),
    }
}

macro_rules! unpack {
    ($args:ident,) => {};
    ($args:ident, $($arg:ident:$kind:ty),+) => {
        let ($($arg,)+): ($($kind,)+) = decode(&$args)?;
    };
}

expose! { Client(sdk::Client) as c {
    create(draft: SandboxDraft) => Ok(Reply::Sandbox(Box::new(c.create_from_draft(draft).await?))),
    connect(id: SandboxId) => Ok(Reply::Sandbox(Box::new(c.connect_sandbox(id).await?))),
    events(following: Following) => Ok(Reply::Events(c.events(following))),
    command_input(id: SandboxId) => Ok(Reply::Input(c.command_input(id))),
    me() => json(c.me().await?),
    sign_out() => json(c.sign_out().await?),
    billing() => json(c.billing().await?),
    checkout() => json(c.checkout().await?),
    billing_portal() => json(c.billing_portal().await?),
    leave_waitlist_details(details:WaitlistDetails) => json(c.leave_waitlist_details(&details).await?),
    api_keys() => json(c.api_keys().await?),
    create_api_key(name:String) => json(c.create_api_key(name).await?),
    revoke_api_key(id:i64) => json(c.revoke_api_key(id).await?),
    ssh_access() => json(c.ssh_access().await?),
    github_ssh_keys() => json(c.github_ssh_keys().await?),
    import_github_ssh_keys(fingerprints:Vec<String>) => json(c.import_github_ssh_keys(fingerprints).await?),
    add_ssh_key(label:String,public_key:String) => json(c.add_ssh_key(label,public_key).await?),
    remove_ssh_key(id:i64) => json(c.remove_ssh_key(id).await?),
    cli_login(token:String) => json(c.cli_login(&token).await?),
    approve_cli_login(token:String) => json(c.approve_cli_login(&token).await?),
    start_login(machine:String) => json(c.start_login(machine).await?),
    collect_login(token:String) => json(c.collect_login(token).await?),
    sandboxes(before:Option<SandboxId>,product:Option<Product>) => json(c.sandboxes(before,product).await?),
    sandbox(id:SandboxId) => json(c.sandbox(id).await?),
    check_form(form:SandboxForm) => json(c.check_form(&form).await?),
    enqueue(draft:SandboxDraft) => json(c.enqueue(&draft).await?),
    branch_sandbox(id:SandboxId,at:BranchSandbox) => json(c.branch_sandbox(id,&at).await?),
    branch_many(id:SandboxId,request:BranchMany) => json(c.branch_many(id,&request).await?),
    sandbox_history(id:SandboxId) => json(c.sandbox_history(id).await?),
    sandbox_boots(id:SandboxId) => json(c.sandbox_boots(id).await?),
    reboot_sandbox(id:SandboxId) => json(c.reboot_sandbox(id).await?),
    upgrade_sandbox(id:SandboxId,release:String) => json(c.upgrade_sandbox(id,&release).await?),
    delete_sandbox(id:SandboxId) => json(c.delete_sandbox(id).await?),
    set_network(id:SandboxId,network:SandboxNetwork) => json(c.set_network(id,&network).await?),
    set_keep_running(id:SandboxId,keep_running:bool) => json(c.set_keep_running(id,keep_running).await?),
    set_evaluation(id:SandboxId,evaluation:Evaluation) => json(c.set_evaluation(id,&evaluation).await?),
    act(id:SandboxId,action:RunAction) => json(c.act(id,action).await?),
    stats(id:SandboxId) => json(c.stats(id).await?),
    timeline(id:SandboxId) => json(c.timeline(id).await?),
    sandbox_output_after(id:SandboxId,offset:u64,stderr_offset:u64) => {
        let output=c.sandbox_output_after(id,offset,stderr_offset).await?.output;
        Ok(Reply::Output(None,output.stdout.into_bytes(),output.stderr.into_bytes()))
    },
    create_build(build:NewBuild) [source] => json(c.create_build(&build,source.unwrap_or_default()).await?),
    builds(before:Option<BuildId>) => json(c.builds(before).await?),
    build(id:BuildId,newer_than:Option<u64>) => json(c.build(id,newer_than).await?),
    build_log(id:BuildId,offset:u64) => frame(c.build_log(id,offset).await?),
    stop_build(id:BuildId) => json(c.stop_build(id).await?),
    delete_build(id:BuildId) => json(c.delete_build(id).await?),
    ci_runs(before:Option<u64>) => json(c.ci_runs(before).await?),
    ci_job(id:SandboxId) => json(c.ci_job(id).await?),
    sandbox_calls(id:SandboxId) => json(c.sandbox_calls(id).await?),
    changed_calls(seen:Vec<CallsSeen>) => json(c.changed_calls(&seen).await?),
    call_output(id:SandboxId,call:u64) => json(c.call_output(id,call).await?),
    seek(id:SandboxId,seek:SeekSandbox,after:Option<u64>) => json(c.seek(id,&seek,after).await?),
    inspection(id:SandboxId) => json(c.inspection(id).await?),
    prepare_inspection(id:SandboxId) => json(c.prepare_inspection(id).await?),
    inspection_stops(id:SandboxId) => json(c.inspection_stops(id).await?),
    inspection_stats(id:SandboxId) => json(c.inspection_stats(id).await?),
    inspection_events(id:SandboxId) => json(c.inspection_events(id).await?),
    step_inspection(id:SandboxId,step:StepSandbox) => json(c.step_inspection(id,&step).await?),
    continue_inspection(id:SandboxId,resume:ContinueSandbox) => json(c.continue_inspection(id,&resume).await?),
    pause_inspection(id:SandboxId) => json(c.pause_inspection(id).await?),
    stop_stack(id:SandboxId,stop:u64) => json(c.stop_stack(id,stop).await?),
    file_status(id:SandboxId,stop:Option<u64>,file:u64) => json(c.file_status(id,stop,file).await?),
    file_entries(id:SandboxId,stop:Option<u64>,file:u64,from:u64) => json(c.file_entries(id,stop,file,from).await?),
    file_bytes(id:SandboxId,stop:Option<u64>,file:u64,offset:u64,length:u32) => json(c.file_bytes(id,stop,file,offset,length).await?),
    file_contents(id:SandboxId,stop:Option<u64>,file:u64) => Ok(Reply::Bytes(c.file_contents(id,stop,file).await?)),
    ask_file_changes(id:SandboxId,request:FileChangesRequest) => json(c.ask_file_changes(id,&request).await?),
    file_changes_after(id:SandboxId,export:RunId,length:u64) => json(c.file_changes_after(id,export,length).await?),
    download_changes(id:SandboxId,export:RunId) => Ok(Reply::Bytes(c.download_changes(id,export).await?)),
    make_film(id:SandboxId) => json(c.make_film(id).await?),
    film(id:SandboxId,offset:Option<u64>) => frame(c.film(id,offset).await?),
    film_header(id:SandboxId) => frame(c.film_header(id).await?),
    stop_screen(id:SandboxId,stop:u64) => match c.stop_screen(id,stop).await? { Some(f)=>frame(f),None=>json(()) },
    live_screen(id:SandboxId,after:Option<u64>) => frame(c.live_screen(id,after).await?),
}}

expose! { SandboxHandle(sdk::Sandbox) as s {
    info() => json((s.id(),s.spec(),s.branched_from())),
    service(name:String) => Ok(Reply::Service(s.service(&name)?)),
    stop_service(name:String) => json(s.stop_service(&name).await?),
    state() => json(s.state().await?),
    pause() => json(s.pause().await?),
    resume() => json(s.resume().await?),
    stop() => json(s.stop().await?),
    wait() => json(s.wait().await?),
    set_network(network:SandboxNetwork) => { s.set_network(&network).await?; json(s.spec()) },
    set_keep_running(keep_running:bool) => { s.set_keep_running(keep_running).await?; json(s.spec()) },
    branch(thread:u64,event:u64) => Ok(Reply::Sandbox(Box::new(s.branch(thread,event).await?))),
    branch_many(thread:u64,event:u64,count:u32) => Ok(Reply::Branches(s.branch_many(thread,event,count).await?)),
    history() => json(s.history().await?),
    boots() => json(s.boots().await?),
    reboot() => Ok(Reply::Sandbox(Box::new(s.reboot().await?))),
    upgrade(release:String) => Ok(Reply::Sandbox(Box::new(s.upgrade(&release).await?))),
    set_evaluation(evaluation:Evaluation) => json(s.set_evaluation(&evaluation).await?),
    seek(target:SeekTarget,watch:Vec<Value>) => Ok(Reply::Point(Box::new(s.seek(target).watches(watches(watch)?).await?))),
    output() => {let output=s.output().await?; Ok(Reply::Output(None,output.stdout.into_bytes(),output.stderr.into_bytes()))},
    start(run:SandboxRun) [stdin] => Ok(Reply::Command(s.start_request(run,stdin).await?)),
    read_file(path:String) => Ok(Reply::Bytes(s.read_file(path).await?)),
    write_file(path:String,mode:Option<u32>) [bytes] => {
        let write=s.write_bytes(path,bytes.unwrap_or_default());
        match mode { Some(mode)=>write.mode(mode),None=>write }.await?;
        json(())
    },
}}

expose! { ServiceHandle(sdk::Service) as s {
    stop() => json(s.stop().await?),
    start(run:SandboxRun) [stdin] => Ok(Reply::Command(s.start_request(run,stdin).await?)),
    read_file(path:String) => Ok(Reply::Bytes(s.read_file(path).await?)),
    write_file(path:String,mode:Option<u32>) [bytes] => {
        let write=s.write_bytes(path,bytes.unwrap_or_default());
        match mode { Some(mode)=>write.mode(mode),None=>write }.await?;
        json(())
    },
}}

expose! { Point(sdk::SandboxPoint) as p {
    info() => json(p.snapshot()),
    step(watch:Vec<Value>) => match p.step().watches(watches(watch)?).await? { Some(point)=>Ok(Reply::Point(Box::new(point))), None=>json(()) },
    branch() => Ok(Reply::Sandbox(Box::new(p.branch().await?))),
    branch_many(count:u32) => Ok(Reply::Branches(p.branch_many(count).await?)),
    read_file(path:String) => Ok(Reply::Bytes(p.read_file(path).await?)),
    file_changes(path:String) => Ok(Reply::Bytes(p.file_changes(path).await?)),
    list_dir(path:String) => json(p.list_dir(path).await?),
    stat(path:String,follow:bool) => json(p.stat(path).follow_symlinks(follow).await?),
}}

expose! { BranchHandle(PendingBranch) as b {
    info() => json(b.id),
    ready() => Ok(Reply::Sandbox(Box::new(b.take().ok_or_else(|| b.taken())?.ready().await?))),
    stop() => match b.take() { Some(branch)=>json(branch.stop().await?), None=>json(()) },
}}

expose! { Command(sdk::Command) as cmd {
    wait() => {let result=cmd.wait().await?; Ok(Reply::Output(Some(result.exit_code),result.stdout,result.stderr))},
    signal(number:i32) => json(cmd.signal(number).await?),
    write_stdin() [data] => json(cmd.write_stdin(&data.unwrap_or_default()).await?),
    close_stdin() => json(cmd.close_stdin().await?),
}}

expose! { Input(sdk::Input) as input {
    run(run:SandboxRun,newest:Option<u64>) => json(input.run(run,newest).await?),
    run_first(run:SandboxRun) => json(input.run_first(run).await?),
    close_stdin(id:u64) => json(input.close_stdin(id).await?),
    stdin(id:u64) [data] => json(input.stdin(id,data.unwrap_or_default()).await?),
    keys(id:u64) [data] => json(input.keys(id,data.unwrap_or_default()).await?),
    flush() => json(input.flush().await?),
}}

expose! { Events(Mutex<sdk::Events>) as events {
    next() => json(events.lock().await.next().await?),
    next_through_outages() => json(events.lock().await.next_through_outages().await?),
}}
