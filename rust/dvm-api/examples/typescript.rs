use std::fs;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../js/src");
    let file = out.join("controller-api.ts");
    if file.exists() {
        fs::remove_file(&file)?;
    }
    let config = ts_rs::Config::from_env()
        .with_large_int("number")
        .with_out_dir(out);
    dvm_api::export_typescript(&config)?;
    let generated = fs::read_to_string(&file)?;
    let lines = generated.lines().map(str::trim_end).collect::<Vec<_>>();
    let desktop_script = serde_json::to_string(dvm_api::DESKTOP_SCRIPT)?;
    fs::write(
        file,
        format!(
            "{}\nexport const DESKTOP_SCRIPT = {desktop_script};\n",
            lines.join("\n")
        ),
    )?;
    Ok(())
}
