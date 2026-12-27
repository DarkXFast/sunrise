#[path = "support/own_sdk.rs"]
mod own_sdk;

use own_sdk::{OwnSdkScratch, passed};
use std::fs;

#[test]
#[ignore = "daily"]
fn check_validates_registration_refusals_and_incomplete_execution() {
    let scratch = OwnSdkScratch::new();
    let root = scratch.root();
    let tool = |dir: &std::path::Path, args: &[&str]| scratch.tool_output(dir, args, None);

    // 1. Valid registration succeeds through `check`.
    let valid = scratch.new_native_mod(
        "valid_reg",
        r#"
#[derive(Default)]
struct ValidMod;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for ValidMod {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        r.register_custom_stat("steps").unwrap();
    }
}
"#,
    );
    passed(tool(&valid, &["check"]));

    // 2. Named refusal fails `check` and names the mod and refusal.
    fs::write(
        valid.join("src/lib.rs"),
        r#"
#[derive(Default)]
struct RefusedMod;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for RefusedMod {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let _ = r.register_custom_stat("dup");
        let _ = r.register_custom_stat("dup");
    }
}
"#,
    )
    .unwrap();
    let refused = tool(&valid, &["check"]);
    assert!(
        !refused.status.success(),
        "expected duplicate registration to fail check:\n{}\n{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("valid_reg") && stderr.contains("dup"),
        "{stderr}"
    );

    // 3. Incomplete execution (early `std::process::exit(0)` in `register`) fails `check`.
    fs::write(
        valid.join("src/lib.rs"),
        r#"
#[derive(Default)]
struct EarlyExitMod;

#[mod_api::sunrise_mod]
impl mod_api::Hooks for EarlyExitMod {
    fn register(&self, _: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        std::process::exit(0);
    }
}
"#,
    )
    .unwrap();
    let incomplete = tool(&valid, &["check"]);
    assert!(
        !incomplete.status.success(),
        "expected early exit(0) in register to fail check:\n{}\n{}",
        String::from_utf8_lossy(&incomplete.stdout),
        String::from_utf8_lossy(&incomplete.stderr)
    );
    let stderr = String::from_utf8_lossy(&incomplete.stderr);
    assert!(
        stderr.contains("before completing") || stderr.contains("completion report"),
        "{stderr}"
    );
    let _ = root;
}
