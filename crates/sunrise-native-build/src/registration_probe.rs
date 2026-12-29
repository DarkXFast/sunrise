//! Host registration probe owned by the native-build plan.
//!
//! Resolves the staged native mods in dependency order for the plan's target side, stages them
//! with the same dependency/feature rewrites as the native build against the verified SDK
//! `api-source`, compiles a probe runner binary with `sunrise-mod-api/testing`, and requires an
//! explicit completion report before accepting registration.
use crate::{api, contract, crates, dependencies, prebuilt};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use sunrise_mod_package::native_route::{self, API_PACKAGE};

const REPORT_ENV: &str = "SUNRISE_REGISTRATION_REPORT";
const RUNNER_PACKAGE: &str = "sunrise_registration_probe";

/// Result of running the host registration probe for a build plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Every resolved native mod completed `Hooks::register` with no refusals and wrote a
    /// verified completion report.
    Passed {
        mods: Vec<String>,
        registrations: usize,
    },
    /// The probe could not run for this plan; compile-only behavior is preserved.
    Skipped(SkipReason),
}

/// Why the host registration probe was skipped for a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// The selected SDK's `sunrise-mod-api` source does not export `testing::collect_registration`.
    SdkLacksTestingExport,
    /// At least one resolved mod uses game engine code (`sunrise-internals`, mixins, etc.)
    /// that cannot be compiled against `api-source` alone.
    RequiresEngine,
    /// At least one resolved mod uses crates.io dependencies or a build script, and registry
    /// execution was not consented (`plan.registry != Some(true)`).
    RegistryNotConsented,
}

#[derive(Debug, Deserialize)]
struct ProbeReport {
    completed: bool,
    mods: Vec<String>,
    registrations: usize,
    refused: Vec<String>,
    failed_mods: Vec<String>,
}

/// Whether `api_source` exports `mod_api::testing::collect_registration` under its `testing` feature.
pub fn sdk_supports_probe(api_source: &Path) -> bool {
    let api_dir = api_source.join("crates/sunrise-mod-api");
    let Ok(manifest_text) = fs::read_to_string(api_dir.join("Cargo.toml")) else {
        return false;
    };
    let Ok(manifest) = manifest_text.parse::<toml::Table>() else {
        return false;
    };
    let has_testing_feature = manifest
        .get("features")
        .and_then(toml::Value::as_table)
        .is_some_and(|features| features.contains_key("testing"));
    if !has_testing_feature {
        return false;
    }
    let Ok(testing_src) = fs::read_to_string(api_dir.join("src/testing.rs")) else {
        return false;
    };
    testing_src.contains("pub fn collect_registration(")
}

/// Run the host registration probe for `plan` using the verified `api_source`.
pub(crate) fn run(plan: &contract::Plan, api_source: &Path) -> Result<Outcome, String> {
    let mods = contract::native_projects(plan)?;
    let (declared, resolution) = contract::code_links(&mods, plan.target.into())?;
    let projects = mods
        .iter()
        .map(api::Project::read)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    if let Some(reason) = prebuilt::refusal(&projects) {
        return Err(reason.to_string());
    }
    if !sdk_supports_probe(api_source) {
        return Ok(Outcome::Skipped(SkipReason::SdkLacksTestingExport));
    }
    if projects.iter().any(|project| {
        native_route::changes_game(&project.bundle.manifest, &project.cargo).is_some()
    }) {
        return Ok(Outcome::Skipped(SkipReason::RequiresEngine));
    }
    let route = prebuilt::Route::of(&projects);
    if route == prebuilt::Route::Registry && plan.registry != Some(true) {
        return Ok(Outcome::Skipped(SkipReason::RegistryNotConsented));
    }

    let api_source = fs::canonicalize(api_source)
        .map_err(|error| format!("{}: {error}", api_source.display()))?;
    fs::create_dir_all(&plan.work).map_err(|error| format!("{}: {error}", plan.work.display()))?;
    let probe_dir = tempfile::tempdir_in(&plan.work)
        .map_err(|error| format!("{}: {error}", plan.work.display()))?;
    let mods_dir = probe_dir.path().join("mods");
    fs::create_dir_all(&mods_dir).map_err(|error| format!("{}: {error}", mods_dir.display()))?;

    let packages: BTreeMap<&str, &str> = resolution
        .order
        .iter()
        .map(|&index| {
            let project = &projects[index];
            (
                project.bundle.manifest.id.as_str(),
                project.package.as_str(),
            )
        })
        .collect();

    let mut members = vec!["runner".to_owned()];
    let mut runner_deps = toml::Table::new();
    let api_dep_path = api_source.join("crates/sunrise-mod-api");
    let mut api_dep = toml::Table::new();
    api_dep.insert("package".into(), API_PACKAGE.into());
    api_dep.insert(
        "path".into(),
        api_dep_path.to_string_lossy().into_owned().into(),
    );
    api_dep.insert(
        "features".into(),
        vec![toml::Value::String("testing".into())].into(),
    );
    runner_deps.insert("mod_api".into(), toml::Value::Table(api_dep));

    let mut expected_ids = Vec::with_capacity(resolution.order.len());
    let mut staged_to_origin: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(resolution.order.len());

    for (position, &index) in resolution.order.iter().enumerate() {
        let project = &projects[index];
        let bundle = project.bundle;
        let id = &bundle.manifest.id;
        let dest = mods_dir.join(id);
        crate::copy_bundle(bundle, &dest)?;
        staged_to_origin.push((dest.clone(), bundle.dir.clone()));

        let mut manifest = project.cargo.clone();
        manifest.remove("workspace");
        if let Some(lib) = manifest.get_mut("lib").and_then(toml::Value::as_table_mut) {
            lib.remove("crate-type");
        }
        rewrite_sdk_and_local_paths(
            &dest,
            Path::new(""),
            &mut manifest,
            &api_source,
            &mut BTreeSet::new(),
        )?;

        let targets: Vec<_> = declared[index]
            .iter()
            .map(|dependency| dependencies::Package {
                dependency,
                package: packages.get(dependency.id.as_str()).copied(),
            })
            .collect();
        let enabled = dependencies::rewrite(id, &mut manifest, &targets)
            .map_err(|error| error.to_string())?;
        fs::write(dest.join("Cargo.toml"), manifest.to_string())
            .map_err(|error| format!("{}: {error}", dest.join("Cargo.toml").display()))?;

        members.push(format!("mods/{id}"));
        let mut dep = toml::Table::new();
        dep.insert("path".into(), format!("../mods/{id}").into());
        dep.insert("package".into(), project.package.clone().into());
        if !enabled.is_empty() {
            dep.insert(
                "features".into(),
                enabled
                    .into_iter()
                    .map(toml::Value::String)
                    .collect::<Vec<_>>()
                    .into(),
            );
        }
        runner_deps.insert(format!("mod_{position}"), toml::Value::Table(dep));
        expected_ids.push(id.clone());
    }

    write_workspace_manifest(probe_dir.path(), &members)?;
    copy_lockfile(probe_dir.path(), &api_source, route, &projects, &resolution)?;
    write_runner_crate(probe_dir.path(), runner_deps, &expected_ids)?;

    let target_dir = plan.work.join("registration-target");
    let executable = build_runner(
        &plan.toolchain,
        probe_dir.path(),
        &target_dir,
        &staged_to_origin,
    )?;

    let report_path = probe_dir.path().join("report.json");
    let output = Command::new(&executable)
        .env(REPORT_ENV, &report_path)
        .output()
        .map_err(|error| format!("could not run registration probe: {error}"))?;

    let report = read_completion_report(&report_path, &output)?;
    if !report.completed {
        return Err("registration probe report was marked incomplete".to_owned());
    }
    if report.mods != expected_ids {
        return Err(format!(
            "registration probe reported mods {:?}, expected {:?}",
            report.mods, expected_ids
        ));
    }
    if !report.refused.is_empty() || !report.failed_mods.is_empty() {
        return Err(format_refusals(&report.refused, &report.failed_mods));
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("registration probe failed with {}", output.status)
        } else {
            format!(
                "registration probe failed with {}:\n{detail}",
                output.status
            )
        });
    }

    Ok(Outcome::Passed {
        mods: report.mods,
        registrations: report.registrations,
    })
}

fn rewrite_sdk_and_local_paths(
    mod_root: &Path,
    relative: &Path,
    manifest: &mut toml::Table,
    api_source: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    const DEPENDENCY_SECTIONS: [&str; 5] = [
        "dependencies",
        "build-dependencies",
        "build_dependencies",
        "dev-dependencies",
        "dev_dependencies",
    ];
    if !visited.insert(relative.to_path_buf()) {
        return Ok(());
    }
    let mut local_children = Vec::new();
    let rewrite_table =
        |table: &mut toml::Table, children: &mut Vec<PathBuf>| -> Result<(), String> {
            for (key, value) in table.iter_mut() {
                let Some(dep) = value.as_table_mut() else {
                    continue;
                };
                let package = dep
                    .get("package")
                    .and_then(toml::Value::as_str)
                    .unwrap_or(key.as_str());
                if let Some(raw_path) = dep
                    .get("path")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned)
                {
                    if let Some(sdk_subpath) = sdk_api_subpath(&raw_path) {
                        let target = api_source.join(sdk_subpath);
                        dep.insert("path".into(), target.to_string_lossy().into_owned().into());
                    } else if package == API_PACKAGE {
                        let target = api_source.join("crates/sunrise-mod-api");
                        dep.insert("path".into(), target.to_string_lossy().into_owned().into());
                    } else {
                        let child = crates::local_path(mod_root, relative, &raw_path)
                            .map_err(|error| format!("local dependency {key}: {error}"))?;
                        children.push(child);
                    }
                }
            }
            Ok(())
        };

    for section in DEPENDENCY_SECTIONS {
        if let Some(table) = manifest
            .get_mut(section)
            .and_then(toml::Value::as_table_mut)
        {
            rewrite_table(table, &mut local_children)?;
        }
    }
    if let Some(targets) = manifest
        .get_mut("target")
        .and_then(toml::Value::as_table_mut)
    {
        for (_, config) in targets.iter_mut() {
            let Some(config) = config.as_table_mut() else {
                continue;
            };
            for section in DEPENDENCY_SECTIONS {
                if let Some(table) = config.get_mut(section).and_then(toml::Value::as_table_mut) {
                    rewrite_table(table, &mut local_children)?;
                }
            }
        }
    }

    for child in local_children {
        let child_manifest_path = mod_root.join(&child).join("Cargo.toml");
        let text = fs::read_to_string(&child_manifest_path)
            .map_err(|error| format!("{}: {error}", child_manifest_path.display()))?;
        let mut child_manifest: toml::Table = text
            .parse()
            .map_err(|error| format!("{}: {error}", child_manifest_path.display()))?;
        rewrite_sdk_and_local_paths(mod_root, &child, &mut child_manifest, api_source, visited)?;
        fs::write(&child_manifest_path, child_manifest.to_string())
            .map_err(|error| format!("{}: {error}", child_manifest_path.display()))?;
    }
    Ok(())
}

/// Extract `<rest>` from a relative SDK path like `.sunrise/sdk/api/<rest>` or `../../.sunrise/sdk/api/<rest>`.
fn sdk_api_subpath(raw: &str) -> Option<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let mut rest = normalized.as_str();
    while let Some(next) = rest.strip_prefix("../") {
        rest = next;
    }
    let tail = rest.strip_prefix(".sunrise/sdk/api/")?;
    let path = Path::new(tail);
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    Some(path.to_path_buf())
}

fn write_workspace_manifest(probe_dir: &Path, members: &[String]) -> Result<(), String> {
    let mut workspace = toml::Table::new();
    workspace.insert("resolver".into(), "2".into());
    workspace.insert(
        "members".into(),
        members
            .iter()
            .map(|member| toml::Value::String(member.clone()))
            .collect::<Vec<_>>()
            .into(),
    );
    let mut root = toml::Table::new();
    root.insert("workspace".into(), toml::Value::Table(workspace));
    let path = probe_dir.join("Cargo.toml");
    fs::write(&path, root.to_string()).map_err(|error| format!("{}: {error}", path.display()))
}

fn copy_lockfile(
    probe_dir: &Path,
    api_source: &Path,
    route: prebuilt::Route,
    projects: &[api::Project<'_>],
    resolution: &dependencies::Resolution,
) -> Result<(), String> {
    let mod_lock = if route == prebuilt::Route::Registry {
        resolution
            .order
            .iter()
            .rev()
            .map(|&index| projects[index].bundle.dir.join("Cargo.lock"))
            .find(|path| path.is_file())
    } else {
        None
    };
    let source = mod_lock.or_else(|| {
        let sdk_lock = api_source.join("Cargo.lock");
        sdk_lock.is_file().then_some(sdk_lock)
    });
    if let Some(lock) = source {
        fs::copy(&lock, probe_dir.join("Cargo.lock"))
            .map_err(|error| format!("{}: {error}", lock.display()))?;
    }
    Ok(())
}

fn write_runner_crate(
    probe_dir: &Path,
    dependencies: toml::Table,
    mod_ids: &[String],
) -> Result<(), String> {
    let runner_dir = probe_dir.join("runner");
    let src_dir = runner_dir.join("src");
    fs::create_dir_all(&src_dir).map_err(|error| format!("{}: {error}", src_dir.display()))?;

    let mut package = toml::Table::new();
    package.insert("name".into(), RUNNER_PACKAGE.into());
    package.insert("version".into(), "0.0.0".into());
    package.insert("edition".into(), "2024".into());
    let mut manifest = toml::Table::new();
    manifest.insert("package".into(), toml::Value::Table(package));
    manifest.insert("dependencies".into(), toml::Value::Table(dependencies));
    let manifest_path = runner_dir.join("Cargo.toml");
    fs::write(&manifest_path, manifest.to_string())
        .map_err(|error| format!("{}: {error}", manifest_path.display()))?;

    let mut ids_literal = String::new();
    let mut entries_literal = String::new();
    for (position, id) in mod_ids.iter().enumerate() {
        ids_literal.push_str(&format!("        {id:?}.to_owned(),\n"));
        entries_literal.push_str(&format!(
            "        mod_api::ModEntry::new({id:?}, mod_{position}::hooks()),\n"
        ));
    }

    let source = format!(
        r#"use std::fmt::Write as _;

fn write_json_string(out: &mut String, value: &str) {{
    out.push('"');
    for ch in value.chars() {{
        match ch {{
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {{
                let _ = write!(out, "\\u{{:04x}}", c as u32);
            }}
            c => out.push(c),
        }}
    }}
    out.push('"');
}}

fn write_json_array(out: &mut String, items: &[String]) {{
    out.push('[');
    for (i, item) in items.iter().enumerate() {{
        if i > 0 {{
            out.push(',');
        }}
        write_json_string(out, item);
    }}
    out.push(']');
}}

fn main() {{
    let report_path = std::env::var_os({REPORT_ENV:?})
        .expect("{REPORT_ENV} must be set");
    let mod_ids: Vec<String> = vec![
{ids_literal}    ];
    let mods = [
{entries_literal}    ];
    let report = mod_api::testing::collect_registration(&mods);
    let mut json = String::new();
    json.push_str("{{\"completed\":true,\"mods\":");
    write_json_array(&mut json, &mod_ids);
    let _ = write!(json, ",\"registrations\":{{}},\"refused\":", report.registrations);
    write_json_array(&mut json, &report.refused);
    json.push_str(",\"failed_mods\":");
    write_json_array(&mut json, &report.failed_mods);
    json.push('}}');
    let report_path = std::path::PathBuf::from(report_path);
    let temp_path = report_path.with_extension("json.tmp");
    std::fs::write(&temp_path, json).expect("writing registration probe report");
    std::fs::rename(&temp_path, &report_path).expect("committing registration probe report");
}}
"#
    );
    let main_path = src_dir.join("main.rs");
    fs::write(&main_path, source).map_err(|error| format!("{}: {error}", main_path.display()))
}

fn build_runner(
    rust: &dyn crate::rust::Toolchain,
    probe_dir: &Path,
    target_dir: &Path,
    staged_to_origin: &[(PathBuf, PathBuf)],
) -> Result<PathBuf, String> {
    let mut command = crate::cargo(rust, probe_dir, "build");
    command.env("CARGO_TARGET_DIR", target_dir).args([
        "--package",
        RUNNER_PACKAGE,
        "--bin",
        RUNNER_PACKAGE,
        "--message-format=json-render-diagnostics",
    ]);
    let output = command
        .output()
        .map_err(|error| format!("could not start cargo build for registration probe: {error}"))?;
    if !output.status.success() {
        let stderr = remap_paths(&String::from_utf8_lossy(&output.stderr), staged_to_origin);
        return Err(format!(
            "registration probe failed to compile ({}):\n{}",
            output.status,
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let executable = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|msg| msg.get("reason").and_then(|v| v.as_str()) == Some("compiler-artifact"))
        .filter(|msg| {
            msg.get("target")
                .and_then(|t| t.get("name"))
                .and_then(|n| n.as_str())
                == Some(RUNNER_PACKAGE)
        })
        .find_map(|msg| {
            msg.get("executable")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
        })
        .ok_or_else(|| "registration probe build produced no executable".to_owned())?;
    Ok(executable)
}

fn remap_paths(text: &str, pairs: &[(PathBuf, PathBuf)]) -> String {
    let mut out = text.to_owned();
    for (staged, origin) in pairs {
        let sep = std::path::MAIN_SEPARATOR;
        out = out.replace(
            &format!("{}{sep}", staged.display()),
            &format!("{}{sep}", origin.display()),
        );
        if let Ok(canonical) = fs::canonicalize(staged) {
            out = out.replace(
                &format!("{}{sep}", canonical.display()),
                &format!("{}{sep}", origin.display()),
            );
        }
    }
    out
}

fn read_completion_report(
    report_path: &Path,
    output: &std::process::Output,
) -> Result<ProbeReport, String> {
    let bytes = match fs::read(report_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            return Err(if detail.is_empty() {
                format!(
                    "registration probe exited ({}) before completing (no completion report written)",
                    output.status
                )
            } else {
                format!(
                    "registration probe exited ({}) before completing (no completion report written):\n{detail}",
                    output.status
                )
            });
        }
        Err(error) => {
            return Err(format!(
                "could not read registration probe report {}: {error}",
                report_path.display()
            ));
        }
    };
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("registration probe wrote an invalid completion report: {error}"))
}

fn format_refusals(refused: &[String], failed_mods: &[String]) -> String {
    let mut lines = Vec::new();
    for refusal in refused {
        lines.push(format!("error: {refusal}"));
    }
    for mod_id in failed_mods {
        lines.push(format!(
            "error: mod {mod_id}: register hook did not complete"
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rust::Unpacked;

    #[test]
    fn rewrites_sdk_dev_dependencies_for_the_probe() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let api_source = root.join("api-source");
        let helper = root.join("helpers/support");
        fs::create_dir_all(&helper).unwrap();
        fs::write(
            helper.join("Cargo.toml"),
            r#"
                [package]
                name = "support"
                version = "0.1.0"
                edition = "2021"

                [dev_dependencies]
                sdk = { package = "sunrise-mod-api", path = "../../.sunrise/sdk/api/crates/sunrise-mod-api", features = ["testing"] }
            "#,
        )
        .unwrap();
        let mut manifest: toml::Table = r#"
            [package]
            name = "probe-demo"
            version = "0.1.0"
            edition = "2024"

            [dev-dependencies]
            sunrise-mod-api = { path = ".sunrise/sdk/api/crates/sunrise-mod-api", features = ["testing"] }

            [target.'cfg(unix)'.dev-dependencies]
            support = { path = "helpers/support" }
            sunrise-mod-vocab = { path = ".sunrise/sdk/api/crates/sunrise-mod-vocab" }
        "#
        .parse()
        .unwrap();
        rewrite_sdk_and_local_paths(
            root,
            Path::new(""),
            &mut manifest,
            &api_source,
            &mut BTreeSet::new(),
        )
        .unwrap();

        let api_path = api_source.join("crates/sunrise-mod-api");
        let vocab_path = api_source.join("crates/sunrise-mod-vocab");
        assert_eq!(
            manifest["dev-dependencies"]["sunrise-mod-api"]["path"].as_str(),
            api_path.to_str()
        );
        assert_eq!(
            manifest["target"]["cfg(unix)"]["dev-dependencies"]["sunrise-mod-vocab"]["path"]
                .as_str(),
            vocab_path.to_str()
        );
        let manifest: toml::Table = fs::read_to_string(helper.join("Cargo.toml"))
            .unwrap()
            .parse()
            .unwrap();
        let sdk = &manifest["dev_dependencies"]["sdk"];
        assert_eq!(sdk["path"].as_str(), api_path.to_str());
        assert_eq!(sdk["features"][0].as_str(), Some("testing"));
    }

    fn current_toolchain(cargo_home: PathBuf) -> Unpacked {
        let out = Command::new("rustc")
            .args(["--print", "sysroot"])
            .output()
            .expect("rustc --print sysroot");
        assert!(out.status.success());
        let sysroot = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        let vv = Command::new("rustc")
            .arg("-vV")
            .output()
            .expect("rustc -vV");
        let target = String::from_utf8_lossy(&vv.stdout)
            .lines()
            .find_map(|line| line.strip_prefix("host:").map(|s| s.trim().to_owned()))
            .expect("rustc host");
        Unpacked {
            dir: sysroot,
            target,
            cargo_home,
            cargo_config: Vec::new(),
            c_bin: None,
        }
    }

    fn write_fake_api_source(root: &Path, with_collect_registration: bool) {
        let api_dir = root.join("crates/sunrise-mod-api");
        fs::create_dir_all(api_dir.join("src")).unwrap();
        let features = if with_collect_registration {
            "[features]\ntesting = []\n"
        } else {
            "[features]\n"
        };
        fs::write(
            api_dir.join("Cargo.toml"),
            format!(
                "[package]\nname = \"sunrise-mod-api\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"mod_api\"\n\n{features}"
            ),
        )
        .unwrap();
        fs::write(
            api_dir.join("src/lib.rs"),
            r#"pub struct Registrar {
    pub mod_id: String,
    pub registrations: usize,
    pub refused: Vec<String>,
}

impl Registrar {
    pub fn record(&mut self) {
        self.registrations += 1;
    }

    pub fn refuse(&mut self, reason: &str) {
        self.refused.push(format!("mod {}: {reason}", self.mod_id));
    }
}

pub struct RegistrationContext;

pub trait Hooks {
    fn register(&self, _r: &mut Registrar, _cx: &RegistrationContext) {}
}

pub struct ModEntry {
    pub id: &'static str,
    pub hooks: Box<dyn Hooks>,
}

impl ModEntry {
    pub fn new(id: &'static str, hooks: Box<dyn Hooks>) -> Self {
        Self { id, hooks }
    }
}

#[cfg(feature = "testing")]
pub mod testing;
"#,
        )
        .unwrap();
        let testing_src = if with_collect_registration {
            r#"pub struct RegistrationReport {
    pub registrations: usize,
    pub refused: Vec<String>,
    pub failed_mods: Vec<String>,
}

pub fn collect_registration(mods: &[crate::ModEntry]) -> RegistrationReport {
    let mut registrar = crate::Registrar {
        mod_id: String::new(),
        registrations: 0,
        refused: Vec::new(),
    };
    let mut failed_mods = Vec::new();
    let cx = crate::RegistrationContext;
    for entry in mods {
        registrar.mod_id = entry.id.to_owned();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            entry.hooks.register(&mut registrar, &cx);
        }));
        if res.is_err() {
            failed_mods.push(entry.id.to_owned());
        }
    }
    RegistrationReport {
        registrations: registrar.registrations,
        refused: registrar.refused,
        failed_mods,
    }
}
"#
        } else {
            "// Older SDK without collect_registration\n"
        };
        fs::write(api_dir.join("src/testing.rs"), testing_src).unwrap();
    }

    fn write_mod(dir: &Path, id: &str, package: &str, manifest_extra: &str, lib_rs: &str) {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("sunrise-mod.toml"),
            format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.2\"\n[native]\ngame = \"26.3\"\nsunrise = \"0123456789abcdef0123456789abcdef01234567\"\n{manifest_extra}"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{package}\"\nversion = \"1.0.0\"\nedition = \"2024\"\n\n[dependencies]\nmod_api = {{ package = \"sunrise-mod-api\", path = \".sunrise/sdk/api/crates/sunrise-mod-api\" }}\n"
            ),
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), lib_rs).unwrap();
    }

    fn make_plan(work: &Path, mods_dir: &Path, target: contract::TargetName) -> contract::Plan {
        contract::Plan {
            contract: contract::CONTRACT,
            work: work.to_path_buf(),
            toolchain: current_toolchain(work.join("cargo-home")),
            package: prebuilt::Package::at(work),
            mods: mods_dir.to_path_buf(),
            target,
            registry: Some(true),
            mixins_from_source: false,
        }
    }

    #[test]
    fn probe_resolves_mod_dependencies_optional_features_and_reports_completion() {
        let scratch = tempfile::tempdir().unwrap();
        let api_source = scratch.path().join("api-source");
        write_fake_api_source(&api_source, true);
        let mods_dir = scratch.path().join("mods");
        write_mod(
            &mods_dir.join("mod-native"),
            "native",
            "check-library-crate",
            "",
            r#"pub fn magic() -> u32 { 1729 }
struct Lib;
impl mod_api::Hooks for Lib {
    fn register(&self, r: &mut mod_api::Registrar, _: &mod_api::RegistrationContext) {
        r.record();
    }
}
pub fn hooks() -> Box<dyn mod_api::Hooks> { Box::new(Lib) }
"#,
        );
        write_mod(
            &mods_dir.join("mod-addon"),
            "addon",
            "addon-pkg",
            "[dependencies]\nnative = { version = \"^1\", optional = true }\n",
            r#"struct Addon;
impl mod_api::Hooks for Addon {
    fn register(&self, r: &mut mod_api::Registrar, _: &mod_api::RegistrationContext) {
        #[cfg(feature = "native")]
        assert_eq!(native::magic(), 1729);
        #[cfg(not(feature = "native"))]
        panic!("expected optional native dependency feature to be enabled");
        r.record();
    }
}
pub fn hooks() -> Box<dyn mod_api::Hooks> { Box::new(Addon) }
"#,
        );
        let plan = make_plan(
            &scratch.path().join("work"),
            &mods_dir,
            contract::TargetName::Client,
        );
        let outcome = run(&plan, &api_source).unwrap();
        assert_eq!(
            outcome,
            Outcome::Passed {
                mods: vec!["native".into(), "addon".into()],
                registrations: 2,
            }
        );
    }

    #[test]
    fn probe_reports_named_refusal_and_rejects_early_exit_zero() {
        let scratch = tempfile::tempdir().unwrap();
        let api_source = scratch.path().join("api-source");
        write_fake_api_source(&api_source, true);

        // Named refusal
        let refused_mods = scratch.path().join("mods-refused");
        write_mod(
            &refused_mods.join("mod-bad"),
            "bad",
            "bad-pkg",
            "",
            r#"struct Bad;
impl mod_api::Hooks for Bad {
    fn register(&self, r: &mut mod_api::Registrar, _: &mod_api::RegistrationContext) {
        r.refuse("duplicate part on test:boiler");
    }
}
pub fn hooks() -> Box<dyn mod_api::Hooks> { Box::new(Bad) }
"#,
        );
        let plan = make_plan(
            &scratch.path().join("work"),
            &refused_mods,
            contract::TargetName::Client,
        );
        let error = run(&plan, &api_source).unwrap_err();
        assert!(
            error.contains("mod bad") && error.contains("duplicate part on test:boiler"),
            "{error}"
        );

        // Incomplete execution (early std::process::exit(0))
        let early_mods = scratch.path().join("mods-early");
        write_mod(
            &early_mods.join("mod-early"),
            "early",
            "early-pkg",
            "",
            r#"struct Early;
impl mod_api::Hooks for Early {
    fn register(&self, _: &mut mod_api::Registrar, _: &mod_api::RegistrationContext) {
        std::process::exit(0);
    }
}
pub fn hooks() -> Box<dyn mod_api::Hooks> { Box::new(Early) }
"#,
        );
        let plan = make_plan(
            &scratch.path().join("work"),
            &early_mods,
            contract::TargetName::Client,
        );
        let error = run(&plan, &api_source).unwrap_err();
        assert!(
            error.contains("before completing") && error.contains("no completion report"),
            "{error}"
        );
    }

    #[test]
    fn probe_skips_when_sdk_lacks_testing_export() {
        let scratch = tempfile::tempdir().unwrap();
        let api_source = scratch.path().join("api-source-old");
        write_fake_api_source(&api_source, false);
        let mods_dir = scratch.path().join("mods");
        write_mod(
            &mods_dir.join("mod-ok"),
            "ok",
            "ok-pkg",
            "",
            "struct OkMod; impl mod_api::Hooks for OkMod {} pub fn hooks() -> Box<dyn mod_api::Hooks> { Box::new(OkMod) }\n",
        );
        let plan = make_plan(
            &scratch.path().join("work"),
            &mods_dir,
            contract::TargetName::Client,
        );
        let outcome = run(&plan, &api_source).unwrap();
        assert_eq!(outcome, Outcome::Skipped(SkipReason::SdkLacksTestingExport));
    }

    #[test]
    fn probe_skips_engine_mods_and_unconsented_registry_mods() {
        let scratch = tempfile::tempdir().unwrap();
        let api_source = scratch.path().join("api-source");
        write_fake_api_source(&api_source, true);

        // Engine mod (uses sunrise-internals)
        let engine_mods = scratch.path().join("mods-engine");
        let engine_dir = engine_mods.join("mod-eng");
        fs::create_dir_all(engine_dir.join("src")).unwrap();
        fs::write(
            engine_dir.join("sunrise-mod.toml"),
            "id = \"eng\"\nname = \"eng\"\nversion = \"1.0.0\"\napi = \"0.2\"\n[native]\ngame = \"26.3\"\nsunrise = \"0123456789abcdef0123456789abcdef01234567\"\n",
        )
        .unwrap();
        fs::write(
            engine_dir.join("Cargo.toml"),
            "[package]\nname = \"eng\"\nversion = \"1.0.0\"\nedition = \"2024\"\n\n[dependencies]\nmod_api = { package = \"sunrise-mod-api\", path = \".sunrise/sdk/api/crates/sunrise-mod-api\" }\nsunrise-internals = { path = \".sunrise/sdk/api/crates/sunrise-internals\" }\n",
        )
        .unwrap();
        fs::write(engine_dir.join("src/lib.rs"), "").unwrap();
        let engine_plan = make_plan(
            &scratch.path().join("work-eng"),
            &engine_mods,
            contract::TargetName::Client,
        );
        assert_eq!(
            run(&engine_plan, &api_source).unwrap(),
            Outcome::Skipped(SkipReason::RequiresEngine)
        );

        // Registry mod without consent (`registry: Some(false)` or `None`)
        let reg_mods = scratch.path().join("mods-reg");
        let reg_dir = reg_mods.join("mod-reg");
        fs::create_dir_all(reg_dir.join("src")).unwrap();
        fs::write(
            reg_dir.join("sunrise-mod.toml"),
            "id = \"reg\"\nname = \"reg\"\nversion = \"1.0.0\"\napi = \"0.2\"\n[native]\ngame = \"26.3\"\nsunrise = \"0123456789abcdef0123456789abcdef01234567\"\n",
        )
        .unwrap();
        fs::write(
            reg_dir.join("Cargo.toml"),
            "[package]\nname = \"reg\"\nversion = \"1.0.0\"\nedition = \"2024\"\n\n[dependencies]\nmod_api = { package = \"sunrise-mod-api\", path = \".sunrise/sdk/api/crates/sunrise-mod-api\" }\nitoa = \"1\"\n",
        )
        .unwrap();
        fs::write(reg_dir.join("src/lib.rs"), "").unwrap();
        let mut reg_plan = make_plan(
            &scratch.path().join("work-reg"),
            &reg_mods,
            contract::TargetName::Client,
        );
        reg_plan.registry = None;
        assert_eq!(
            run(&reg_plan, &api_source).unwrap(),
            Outcome::Skipped(SkipReason::RegistryNotConsented)
        );
    }
}
