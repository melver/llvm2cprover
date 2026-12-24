// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The llvm2cprover Authors

use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

fn input_file(contents: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "llvm2cprover-cli-{}-{}.ll",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos()
    ));
    fs::write(&path, contents).expect("failed to write test input");
    path
}

fn run(input: &std::path::Path, diagnostics: Option<&str>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"));
    command.arg("--input-format").arg("ll");
    if let Some(format) = diagnostics {
        command.arg("--diagnostics").arg(format);
    }
    command
        .arg(input)
        .output()
        .expect("failed to run llvm2cprover")
}

#[test]
fn json_reports_structured_unsupported_inline_asm() {
    let input = input_file(
        r#"
define void @f() !dbg !10 {
entry:
  call void asm sideeffect "nop", "~{memory}"(), !dbg !18
  ret void, !dbg !19
}

!llvm.dbg.cu = !{!0}
!llvm.module.flags = !{!2, !3}
!0 = distinct !DICompileUnit(language: DW_LANG_C11, file: !1, producer: "clang", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)
!1 = !DIFile(filename: "/tmp/inline_asm.c", directory: "")
!2 = !{i32 7, !"Dwarf Version", i32 5}
!3 = !{i32 2, !"Debug Info Version", i32 3}
!10 = distinct !DISubprogram(name: "f", scope: !1, file: !1, line: 3, type: !12, scopeLine: 3, spFlags: DISPFlagDefinition, unit: !0)
!12 = !DISubroutineType(types: !13)
!13 = !{null}
!18 = !DILocation(line: 4, column: 3, scope: !10)
!19 = !DILocation(line: 5, column: 3, scope: !10)
"#,
    );
    let output = run(&input, Some("json"));
    fs::remove_file(input).expect("failed to remove test input");

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("stderr was not UTF-8");
    assert_eq!(
        stderr.lines().count(),
        1,
        "expected one JSON object: {stderr}"
    );
    let diagnostic: Value = serde_json::from_str(stderr.trim()).expect("stderr was not JSON");
    assert_eq!(diagnostic["kind"], "unsupported_feature");
    assert_eq!(diagnostic["unsupported_feature"], "inline_asm");
    assert_eq!(diagnostic["symbol"], "f");
    assert_eq!(diagnostic["location"]["file"], "/tmp/inline_asm.c");
    assert_eq!(diagnostic["location"]["function"], "f");
    assert_eq!(diagnostic["location"]["start_line"], 4);
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("inline asm")
    );
}

#[test]
fn json_normalizes_generic_parse_errors() {
    let input = input_file("not LLVM IR\n");
    let output = run(&input, Some("json"));
    fs::remove_file(input).expect("failed to remove test input");

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("stderr was not UTF-8");
    assert_eq!(
        stderr.lines().count(),
        1,
        "expected one JSON object: {stderr}"
    );
    let diagnostic: Value = serde_json::from_str(stderr.trim()).expect("stderr was not JSON");
    assert_eq!(diagnostic["kind"], "error");
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("failed to parse LLVM IR")
    );
    assert!(diagnostic.get("unsupported_feature").is_none());
}

#[test]
fn text_diagnostics_remain_the_default() {
    let input = input_file("not LLVM IR\n");
    let output = run(&input, None);
    fs::remove_file(input).expect("failed to remove test input");

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("stderr was not UTF-8");
    assert!(
        stderr.starts_with("Error: failed to parse LLVM IR:"),
        "{stderr}"
    );
    assert!(serde_json::from_str::<Value>(&stderr).is_err());
}

#[test]
fn granular_unsound_report_inventories_translation_assumptions() {
    let input = input_file(
        r#"
source_filename = "/tmp/report.c"
target datalayout = "e-m:e-p:64:64-i64:64-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

declare void @llvm.va_start.p0(ptr)
declare void @llvm.va_end.p0(ptr)
declare i32 @missing()
declare i32 @unused()
declare i32 @contracted(i32)
declare void @__CPROVER_assert(i1, ptr)
declare ptr @malloc(i64)

define i32 @model(i32 %x) {
entry:
  ret i32 %x
}

define i32 @f(ptr %ap, ...) !dbg !10 {
entry:
  call void @llvm.va_start.p0(ptr %ap), !dbg !18
  %a = call i32 @missing(), !dbg !19
  %b = call i32 @contracted(i32 %a), !dbg !20
  call void @__CPROVER_assert(i1 true, ptr null), !dbg !20
  %allocation = call ptr @malloc(i64 1), !dbg !20
  call void @llvm.va_end.p0(ptr %ap), !dbg !21
  ret i32 %b, !dbg !22
}

!llvm.dbg.cu = !{!0}
!llvm.module.flags = !{!2, !3}
!0 = distinct !DICompileUnit(language: DW_LANG_C11, file: !1, producer: "clang", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)
!1 = !DIFile(filename: "/tmp/report.c", directory: "")
!2 = !{i32 7, !"Dwarf Version", i32 5}
!3 = !{i32 2, !"Debug Info Version", i32 3}
!10 = distinct !DISubprogram(name: "f", scope: !1, file: !1, line: 3, type: !12, scopeLine: 3, spFlags: DISPFlagDefinition, unit: !0)
!12 = !DISubroutineType(types: !13)
!13 = !{!14, !15}
!14 = !DIBasicType(name: "int", size: 32, encoding: DW_ATE_signed)
!15 = !DIDerivedType(tag: DW_TAG_pointer_type, baseType: null, size: 64)
!18 = !DILocation(line: 4, column: 3, scope: !10)
!19 = !DILocation(line: 5, column: 11, scope: !10)
!20 = !DILocation(line: 6, column: 11, scope: !10)
!21 = !DILocation(line: 7, column: 3, scope: !10)
!22 = !DILocation(line: 8, column: 3, scope: !10)
"#,
    );
    let manifest = input.with_extension("toml");
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    fs::write(
        &manifest,
        r#"
[functions.contracted]
model = "model"
"#,
    )
    .expect("failed to write contract manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--unsound=varargs")
        .arg("--contracts")
        .arg(&manifest)
        .arg("--output")
        .arg(&goto)
        .arg("--report")
        .arg(&report)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "granular selection should not warn"
    );
    let report_json: Value = serde_json::from_slice(&fs::read(&report).expect("missing report"))
        .expect("invalid report");
    assert_eq!(report_json["schema_version"], 5);
    assert_eq!(report_json["machine_model"], "lp64");
    assert_eq!(report_json["target_triple"], "x86_64-unknown-linux-gnu");
    assert_eq!(
        report_json["data_layout"],
        "e-m:e-p:64:64-i64:64-n8:16:32:64-S128"
    );
    assert_eq!(
        report_json["undefined_functions"],
        serde_json::json!(["missing"])
    );
    assert_eq!(report_json["approximations"].as_array().unwrap().len(), 2);
    assert_eq!(report_json["approximations"][0]["feature"], "varargs");
    assert_eq!(report_json["approximations"][0]["function"], "f");
    assert_eq!(
        report_json["approximations"][0]["location"]["file"],
        "/tmp/report.c"
    );
    assert_eq!(report_json["contracts"][0]["function"], "contracted");
    assert_eq!(report_json["contracts"][0]["reliance"], "instrumentation");
    assert_eq!(report_json["contracts"][0]["model"], "model");
    assert_eq!(report_json["contracts"][0]["discharged"], false);

    for path in [&input, &manifest, &goto, &report] {
        fs::remove_file(path).expect("failed to remove test artifact");
    }
}

#[test]
fn report_distinguishes_contract_replacement_reliance() {
    let input = input_file(
        r#"
define i32 @target(i32 %x) {
entry:
  ret i32 %x
}

define i32 @snapshot_target(i32 %x) {
entry:
  ret i32 %x
}
define i1 @ensures_target(i32 %x, i32 %snapshot, i32 %result) {
entry:
  %snapshot.same = icmp eq i32 %x, %snapshot
  %result.same = icmp eq i32 %x, %result
  %same = and i1 %snapshot.same, %result.same
  ret i1 %same
}
define i32 @main() {
entry:
  %result = call i32 @target(i32 1)
  ret i32 %result
}
"#,
    );
    let manifest = input.with_extension("toml");
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    fs::write(
        &manifest,
        r#"
[functions.target]
snapshot = "snapshot_target"
ensures = "ensures_target"
assigns = []
"#,
    )
    .expect("failed to write contract manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--contracts")
        .arg(&manifest)
        .arg("--replace-with-contract")
        .arg("target")
        .arg("--output")
        .arg(&goto)
        .arg("--report")
        .arg(&report)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: Value = serde_json::from_slice(&fs::read(&report).expect("missing report"))
        .expect("invalid report");
    assert_eq!(report_json["contracts"][0]["function"], "target");
    assert_eq!(report_json["contracts"][0]["reliance"], "replacement");
    assert_eq!(report_json["contracts"][0]["snapshot"], "snapshot_target");
    assert_eq!(
        report_json["contracts"][0]["assigns"],
        serde_json::json!([])
    );
    assert_eq!(report_json["contracts"][0]["discharged"], false);

    for path in [&input, &manifest, &goto, &report] {
        fs::remove_file(path).expect("failed to remove test artifact");
    }
}

#[test]
fn report_marks_selected_enforcement_obligation() {
    let input = input_file(
        r#"
define i32 @target(i32 %x) {
entry:
  ret i32 %x
}
"#,
    );
    let manifest = input.with_extension("toml");
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    fs::write(
        &manifest,
        r#"
[functions.target]
assigns = []
"#,
    )
    .expect("failed to write contract manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--contracts")
        .arg(&manifest)
        .arg("--enforce-contract")
        .arg("target")
        .arg("--output")
        .arg(&goto)
        .arg("--report")
        .arg(&report)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: Value = serde_json::from_slice(&fs::read(&report).expect("missing report"))
        .expect("invalid report");
    assert_eq!(report_json["contracts"][0]["function"], "target");
    assert_eq!(report_json["contracts"][0]["reliance"], "enforcement");
    assert_eq!(report_json["contracts"][0]["discharged"], true);

    for path in [&input, &manifest, &goto, &report] {
        fs::remove_file(path).expect("failed to remove test artifact");
    }
}

#[test]
fn report_inventories_applied_inline_asm_models() {
    let input = input_file(
        r#"
define i32 @model(i32 %value) {
entry:
  ret i32 %value
}

define i32 @f(i32 %value) {
entry:
  %result = call i32 asm sideeffect "opaque", "=r,r"(i32 %value)
  ret i32 %result
}
"#,
    );
    let manifest = input.with_extension("toml");
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    fs::write(
        &manifest,
        r#"
[[inline_asm]]
asm = "opaque"
constraints = "=r,r"
dialect = "att"
side_effects = true
align_stack = false
model = "model"
"#,
    )
    .expect("failed to write inline asm manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--contracts")
        .arg(&manifest)
        .arg("--report")
        .arg(&report)
        .arg("--output")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let report_json: Value = serde_json::from_slice(&fs::read(&report).expect("missing report"))
        .expect("invalid report");
    assert_eq!(report_json["schema_version"], 5);
    assert_eq!(report_json["inline_asm_models"][0]["asm"], "opaque");
    assert_eq!(report_json["inline_asm_models"][0]["constraints"], "=r,r");
    assert_eq!(report_json["inline_asm_models"][0]["dialect"], "att");
    assert_eq!(report_json["inline_asm_models"][0]["side_effects"], true);
    assert_eq!(report_json["inline_asm_models"][0]["align_stack"], false);
    assert_eq!(report_json["inline_asm_models"][0]["function"], "f");
    assert_eq!(
        report_json["inline_asm_models"][0]["signature"],
        "i32 (i32)"
    );
    assert_eq!(report_json["inline_asm_models"][0]["model"], "model");
    assert_eq!(report_json["inline_asm_models"][0]["discharged"], false);

    for path in [&input, &manifest, &goto, &report] {
        fs::remove_file(path).expect("failed to remove test artifact");
    }
}

#[test]
fn bare_unsound_warning_does_not_corrupt_json_failures() {
    let input = input_file(
        r#"
define void @f() {
entry:
  call void asm sideeffect "nop", "~{memory}"()
  ret void
}
"#,
    );
    let report = input.with_extension("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--unsound")
        .arg("--diagnostics=json")
        .arg("--report")
        .arg(&report)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    fs::remove_file(input).expect("failed to remove test input");

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("stderr was not UTF-8");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    let diagnostic: Value = serde_json::from_str(stderr.trim()).expect("stderr was not JSON");
    assert_eq!(diagnostic["unsupported_feature"], "inline_asm");
    assert!(!stderr.contains("Warning:"), "{stderr}");
    assert!(
        !report.exists(),
        "failed translation must not emit a report"
    );
}

#[test]
fn bare_unsound_warns_after_success() {
    let input = input_file(
        r#"
define void @f(ptr %ap, ...) {
entry:
  call void @llvm.va_start.p0(ptr %ap)
  ret void
}
declare void @llvm.va_start.p0(ptr)
"#,
    );
    let goto = input.with_extension("goto");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--unsound")
        .arg("--output")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("bare --unsound"));
    fs::remove_file(input).expect("failed to remove test input");
    fs::remove_file(goto).expect("failed to remove goto output");
}

#[test]
fn emits_deterministic_inline_asm_manifest_with_exact_strings_and_signatures() {
    let input = input_file(
        r#"
define i32 @z_caller(i32 %value) {
entry:
  %result = call i32 asm sideeffect "z \22quoted\22\09$0\0Aline", "=r,r"(i32 %value)
  ret i32 %result
}

define i32 @a_caller(i32 %value) {
entry:
  %result = call i32 asm sideeffect "z \22quoted\22\09$0\0Aline", "=r,r"(i32 %value)
  ret i32 %result
}

define { i32, i32 } @pair(i32 %value) {
entry:
  %result = call { i32, i32 } asm inteldialect "a'''b\0Aline", "=r,=r,r"(i32 %value)
  ret { i32, i32 } %result
}
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--emit-asm-manifest")
        .arg(&input)
        .output()
        .expect("failed to emit inline asm manifest");
    fs::remove_file(input).expect("failed to remove test input");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("manifest was not UTF-8");
    let stderr = String::from_utf8(output.stderr).expect("stderr was not UTF-8");
    let manifest: toml::Value = toml::from_str(&stdout).expect("manifest was not valid TOML");
    let entries = manifest["inline_asm"]
        .as_array()
        .expect("missing inline_asm entries");

    assert_eq!(
        entries.len(),
        2,
        "identical templates should be deduplicated"
    );
    assert_eq!(entries[0]["asm"].as_str(), Some("a'''b\nline"));
    assert_eq!(entries[0]["dialect"].as_str(), Some("intel"));
    assert_eq!(entries[1]["asm"].as_str(), Some("z \"quoted\"\t$0\nline"));
    assert!(stdout.contains("# Enclosing functions: \"a_caller\", \"z_caller\""));
    assert!(stdout.contains("# Required model signature: { i32, i32 } @model(i32)"));
    assert!(stdout.contains("# Required model signature: i32 @model(i32)"));
    assert!(stderr.contains("2 distinct inline-assembly template(s) from 3 unmatched site(s)"));
}

#[test]
fn asm_manifest_omits_sites_matched_by_loaded_manifests() {
    let input = input_file(
        r#"
define i32 @first(i32 %value) {
entry:
  %result = call i32 asm sideeffect "opaque", "=r,r"(i32 %value)
  ret i32 %result
}

define i32 @second(i32 %value) {
entry:
  %result = call i32 asm sideeffect "opaque", "=r,r"(i32 %value)
  ret i32 %result
}
"#,
    );
    let manifest = input.with_extension("toml");
    fs::write(
        &manifest,
        r#"
[[inline_asm]]
asm = "opaque"
constraints = "=r,r"
dialect = "att"
side_effects = true
align_stack = false
function = "first"
model = "model_first"
"#,
    )
    .expect("failed to write existing manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--emit-asm-manifest")
        .arg("--contracts")
        .arg(&manifest)
        .arg(&input)
        .output()
        .expect("failed to emit inline asm manifest");
    let existing = fs::read_to_string(&manifest).expect("failed to reread existing manifest");
    fs::remove_file(input).expect("failed to remove test input");
    fs::remove_file(manifest).expect("failed to remove existing manifest");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("manifest was not UTF-8");
    assert!(stdout.contains("# Enclosing functions: \"second\""));
    assert!(stdout.contains("function = \"second\""));
    assert!(!stdout.contains("# Enclosing functions: \"first\""));
    llvm2cprover::contracts::parse_contracts(&format!("{existing}\n{stdout}"))
        .expect("existing and generated manifests should compose");
    assert!(String::from_utf8_lossy(&output.stderr).contains("from 1 unmatched site(s)"));
}

#[test]
fn asm_manifest_qualifies_polymorphic_templates_by_signature() {
    let input = input_file(
        r#"
define i32 @scalar32(i32 %value) {
entry:
  %result = call i32 asm sideeffect "polymorphic", "=r,r"(i32 %value)
  ret i32 %result
}

define i64 @scalar64(i64 %value) {
entry:
  %result = call i64 asm sideeffect "polymorphic", "=r,r"(i64 %value)
  ret i64 %result
}

define void @mixed() {
entry:
  %first = call i32 asm sideeffect "polymorphic", "=r,r"(i32 1)
  %second = call i64 asm sideeffect "polymorphic", "=r,r"(i64 1)
  ret void
}
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--emit-asm-manifest")
        .arg(&input)
        .output()
        .expect("failed to emit inline asm manifest");
    fs::remove_file(input).expect("failed to remove test input");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("manifest was not UTF-8");
    let generated: toml::Value = toml::from_str(&stdout).expect("manifest was not valid TOML");
    let entries = generated["inline_asm"]
        .as_array()
        .expect("missing inline_asm entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["signature"].as_str(), Some("i32 (i32)"));
    assert_eq!(entries[1]["signature"].as_str(), Some("i64 (i64)"));
    assert!(entries[0].get("function").is_none());
    assert!(entries[1].get("function").is_none());
    assert!(stdout.contains("# Enclosing functions: \"mixed\", \"scalar32\""));
    assert!(stdout.contains("# Enclosing functions: \"mixed\", \"scalar64\""));
    llvm2cprover::contracts::parse_contracts(&stdout)
        .expect("signature-qualified manifest entries should not overlap");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("1 distinct inline-assembly template(s) from 4 unmatched site(s)")
    );
}

#[test]
fn asm_manifest_uses_compact_named_struct_signatures_and_composes_across_entries() {
    let input = input_file(
        r#"
%"Pair (32)" = type { i32, i32 }

define %"Pair (32)" @scalar32(i32 %value) {
entry:
  %result = call %"Pair (32)" asm sideeffect "polymorphic", "=r,=r,r"(i32 %value)
  ret %"Pair (32)" %result
}

define { i64, i64 } @scalar64(i64 %value) {
entry:
  %result = call { i64, i64 } asm sideeffect "polymorphic", "=r,=r,r"(i64 %value)
  ret { i64, i64 } %result
}
"#,
    );
    let first = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args([
            "--input-format=ll",
            "--emit-asm-manifest",
            "--entry",
            "scalar32",
        ])
        .arg(&input)
        .output()
        .expect("failed to emit manifest for scalar32");
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_toml = String::from_utf8(first.stdout).expect("manifest was not UTF-8");
    assert!(first_toml.contains(r#"# Required model signature: %"Pair (32)" @model(i32)"#));
    let first_doc: toml::Value = toml::from_str(&first_toml).expect("manifest was not valid TOML");
    let first_entries = first_doc["inline_asm"]
        .as_array()
        .expect("missing inline_asm entries");
    assert_eq!(first_entries.len(), 1);
    assert_eq!(
        first_entries[0]["signature"].as_str(),
        Some(r#"%"Pair (32)" (i32)"#)
    );

    let first_manifest = input.with_extension("first.toml");
    fs::write(&first_manifest, &first_toml).expect("failed to write first manifest");
    let second = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args([
            "--input-format=ll",
            "--emit-asm-manifest",
            "--entry",
            "scalar64",
            "--contracts",
        ])
        .arg(&first_manifest)
        .arg(&input)
        .output()
        .expect("failed to emit manifest for scalar64");
    fs::remove_file(&input).expect("failed to remove test input");
    fs::remove_file(&first_manifest).expect("failed to remove first manifest");

    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second_toml = String::from_utf8(second.stdout).expect("manifest was not UTF-8");
    let second_doc: toml::Value =
        toml::from_str(&second_toml).expect("manifest was not valid TOML");
    let second_entries = second_doc["inline_asm"]
        .as_array()
        .expect("missing inline_asm entries");
    assert_eq!(second_entries.len(), 1);
    assert_eq!(
        second_entries[0]["signature"].as_str(),
        Some("{ i64, i64 } (i64)")
    );
    llvm2cprover::contracts::parse_contracts(&format!("{first_toml}\n{second_toml}"))
        .expect("entry-scoped manifests for distinct signatures should compose");

    let unnamed = input_file(
        r#"
%0 = type { i32, i32 }

define %0 @unnamed_pair(i32 %value) {
entry:
  %result = call %0 asm sideeffect "polymorphic", "=r,=r,r"(i32 %value)
  ret %0 %result
}
"#,
    );
    let unnamed_out = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--input-format=ll", "--emit-asm-manifest"])
        .arg(&unnamed)
        .output()
        .expect("failed to run llvm2cprover on unnamed struct asm");
    fs::remove_file(&unnamed).expect("failed to remove unnamed test input");
    assert!(!unnamed_out.status.success());
    assert!(
        String::from_utf8_lossy(&unnamed_out.stderr).contains("unnamed identified struct"),
        "{}",
        String::from_utf8_lossy(&unnamed_out.stderr)
    );
}

#[test]
fn asm_manifest_supports_entry_and_pre_passes() {
    let input = input_file(
        r#"
@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @init_ctor, ptr null }]

define void @init_ctor() {
entry:
  call void asm sideeffect "nop", ""()
  ret void
}

define void @dead_fn() {
entry:
  call void asm sideeffect "ud2", ""()
  ret void
}

define void @main() {
entry:
  br i1 false, label %dead, label %live
dead:
  call void asm sideeffect "hlt", ""()
  ret void
live:
  call void asm sideeffect "pause", ""()
  ret void
}
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args([
            "--input-format=ll",
            "--emit-asm-manifest",
            "--entry",
            "main",
            "--pre-passes",
            "simplifycfg",
        ])
        .arg(&input)
        .output()
        .expect("failed to emit scoped inline asm manifest");
    fs::remove_file(input).expect("failed to remove test input");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("manifest was not UTF-8");
    let generated: toml::Value = toml::from_str(&stdout).expect("manifest was not valid TOML");
    let entries = generated["inline_asm"]
        .as_array()
        .expect("missing inline_asm entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["asm"].as_str(), Some("nop"));
    assert_eq!(entries[1]["asm"].as_str(), Some("pause"));
}

#[test]
fn unsound_module_asm_is_reported() {
    let input = input_file(
        r#"
module asm ".symver memcpy, memcpy@GLIBC_2.2.5"

define void @main() {
entry:
  ret void
}
"#,
    );
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--unsound=module-asm")
        .arg("--output")
        .arg(&goto)
        .arg("--report")
        .arg(&report)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: Value = serde_json::from_slice(&fs::read(&report).expect("missing report"))
        .expect("invalid report");
    assert_eq!(report_json["approximations"][0]["feature"], "module-asm");
    assert!(report_json["approximations"][0].get("function").is_none());

    for path in [&input, &goto, &report] {
        fs::remove_file(path).expect("failed to remove test artifact");
    }
}

#[test]
fn unsound_poison_flags_are_reported_once_per_function() {
    let input = input_file(
        r#"
define i32 @f(i32 %a, i32 %b) {
entry:
  %x = add nsw i32 %a, %b
  %y = udiv exact i32 %x, %b
  ret i32 %y
}

define i32 @g(i32 %a, i32 %b) {
entry:
  %x = add i32 %a, %b
  ret i32 %x
}
"#,
    );
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--unsound=poison-flags")
        .arg("--output")
        .arg(&goto)
        .arg("--report")
        .arg(&report)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: Value = serde_json::from_slice(&fs::read(&report).expect("missing report"))
        .expect("invalid report");
    let approximations = report_json["approximations"]
        .as_array()
        .expect("approximations");
    assert_eq!(approximations.len(), 1, "{approximations:?}");
    assert_eq!(approximations[0]["feature"], "poison-flags");
    assert_eq!(approximations[0]["function"], "f");

    for path in [&input, &goto, &report] {
        fs::remove_file(path).expect("failed to remove test artifact");
    }
}

#[test]
fn asm_manifest_reports_unmodellable_assembly_and_skips_noop_barriers() {
    let input = input_file(
        r#"
module asm "nop"

define void @main() {
entry:
  call void asm sideeffect "\0A# barrier\0A\09", "~{memory}"()
  call void asm sideeffect unwind "cannot model", ""()
  ret void
}

define void @asm_goto() {
entry:
  callbr void asm sideeffect "", "!i"()
      to label %fallthrough [label %indirect]
fallthrough:
  ret void
indirect:
  ret void
}
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--emit-asm-manifest")
        .arg(&input)
        .output()
        .expect("failed to emit inline asm manifest");
    fs::remove_file(input).expect("failed to remove test input");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("manifest was not UTF-8");
    let generated: toml::Value = toml::from_str(&stdout).expect("manifest was not valid TOML");
    assert_eq!(generated["inline_asm"][0]["asm"].as_str(), Some(""));
    assert!(stdout.contains("# Enclosing functions: \"asm_goto\""));
    let stderr = String::from_utf8(output.stderr).expect("stderr was not UTF-8");
    assert!(stderr.contains("1 distinct inline-assembly template(s) from 1 unmatched site(s)"));
    assert!(stderr.contains("omitted 1 unwind-capable inline-assembly site(s)"));
    assert!(stderr.contains("omitted module-level inline assembly"));
}

#[test]
fn asm_manifest_rejects_non_utf8_exact_match_keys() {
    let input = input_file(
        r#"
define void @main() {
entry:
  call void asm sideeffect "invalid\FF", ""()
  ret void
}
"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--emit-asm-manifest")
        .arg(&input)
        .output()
        .expect("failed to run inline asm manifest generation");
    fs::remove_file(input).expect("failed to remove test input");

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("inline-assembly template is not valid UTF-8")
    );
}

#[test]
fn entry_scopes_report_and_project_wide_contracts_to_cone_of_influence() {
    let input = input_file(
        r#"
declare i32 @reachable_extern(i32)
declare i32 @unreachable_extern(i32)
declare i32 @behind_modeled_extern(i32)

define i32 @modeled_step(i32 %x) {
entry:
  %v = call i32 @behind_modeled_extern(i32 %x)
  call void asm sideeffect "ud2", ""()
  ret i32 %v
}

define i32 @model_modeled_step(i32 %x) {
entry:
  %v = call i32 @reachable_extern(i32 %x)
  ret i32 %v
}

define i32 @harness() {
entry:
  %r = call i32 @modeled_step(i32 1)
  ret i32 %r
}

define i32 @other_entry() {
entry:
  %u = call i32 @unreachable_extern(i32 2)
  call void asm sideeffect "int3", ""()
  ret i32 %u
}
"#,
    );
    let manifest = input.with_extension("toml");
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    fs::write(
        &manifest,
        r#"
[functions.modeled_step]
model = "model_modeled_step"

[functions.other_contract_target]
requires = "missing_other_requires"
"#,
    )
    .expect("failed to write contract manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--entry")
        .arg("harness")
        .arg("--contracts")
        .arg(&manifest)
        .arg("--report")
        .arg(&report)
        .arg("-o")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    fs::remove_file(&input).expect("failed to remove test input");
    fs::remove_file(&manifest).expect("failed to remove contract manifest");
    let _ = fs::remove_file(&goto);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&report).expect("missing report"))
            .expect("report was not valid JSON");
    fs::remove_file(&report).expect("failed to remove report");

    assert_eq!(
        report_json["undefined_functions"],
        serde_json::json!(["reachable_extern"])
    );
    assert_eq!(report_json["undefined_globals"], serde_json::json!([]));
    assert_eq!(
        report_json["contracts"],
        serde_json::json!([
            {
                "function": "modeled_step",
                "reliance": "instrumentation",
                "model": "model_modeled_step",
                "discharged": false,
            }
        ])
    );
}

#[test]
fn report_lists_referenced_undefined_globals_in_entry_cone() {
    let input = input_file(
        r#"
@defined_g = global i32 7
@reachable_ext = external global i32
@unused_ext = external global i32
@unreachable_ext = external global i32

define i32 @dead() {
entry:
  %v = load i32, ptr @unreachable_ext, align 4
  ret i32 %v
}

define i32 @main() {
entry:
  %a = load i32, ptr @defined_g, align 4
  %b = load i32, ptr @reachable_ext, align 4
  %sum = add i32 %a, %b
  ret i32 %sum
}
"#,
    );
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--input-format=ll", "--entry", "main", "--report"])
        .arg(&report)
        .arg("-o")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    fs::remove_file(&input).expect("failed to remove test input");
    let _ = fs::remove_file(&goto);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&report).expect("missing report"))
            .expect("report was not valid JSON");
    fs::remove_file(&report).expect("failed to remove report");

    assert_eq!(
        report_json["undefined_globals"],
        serde_json::json!(["reachable_ext"])
    );
}

#[test]
fn report_omits_unused_and_dce_dead_constant_undefined_globals() {
    let input = input_file(
        r#"
@live_ext = external global i32
@unused_ext = external global i32
@dce_ext = external global [4 x i8]
declare i32 @pers_ext(...)

define i32 @main() personality ptr @pers_ext {
entry:
  %dead = load i8, ptr getelementptr ([4 x i8], ptr @dce_ext, i64 0, i64 1), align 1
  %live = load i32, ptr @live_ext, align 4
  ret i32 %live
}
"#,
    );
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--input-format=ll", "--pre-passes", "dce", "--report"])
        .arg(&report)
        .arg("-o")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    fs::remove_file(&input).expect("failed to remove test input");
    let _ = fs::remove_file(&goto);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&report).expect("missing report"))
            .expect("report was not valid JSON");
    fs::remove_file(&report).expect("failed to remove report");

    assert_eq!(
        report_json["undefined_globals"],
        serde_json::json!(["live_ext"])
    );
    assert_eq!(
        report_json["undefined_functions"],
        serde_json::json!(["pers_ext"])
    );
}

#[test]
fn emit_llvm_writes_transformed_bitcode() {
    let input = input_file(
        r#"
define void @f() {
entry:
  ret void
}
"#,
    );
    let bitcode = input.with_extension("bc");
    let emit = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args([
            "--input-format",
            "ll",
            "--rename-prefix",
            "p_",
            "--emit-llvm",
            "-o",
        ])
        .arg(&bitcode)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let bytes = fs::read(&bitcode).expect("--emit-llvm must write the -o path");
    assert!(bytes.starts_with(b"BC\xc0\xde"), "not LLVM bitcode");

    // The emitted module carries the renamed definition: it is a valid entry, the old name is not.
    let goto = input.with_extension("goto");
    let entry = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
            .args(["--entry", name, "-o"])
            .arg(&goto)
            .arg(&bitcode)
            .output()
            .expect("failed to run llvm2cprover")
            .status
            .success()
    };
    assert!(entry("p_f"));
    assert!(!entry("f"));
    for path in [input, bitcode, goto] {
        let _ = fs::remove_file(path);
    }
}

#[test]
fn emit_llvm_requires_output() {
    // Without -o there is no safe default: for a `.bc` input it would be the input itself.
    let input = input_file("define void @f() {\nentry:\n  ret void\n}\n");
    let before = fs::read(&input).expect("failed to read test input");
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--rename-prefix", "p_", "--emit-llvm"])
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    let after = fs::read(&input).expect("failed to read test input");
    let _ = fs::remove_file(&input);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--output"));
    assert_eq!(before, after);
}

#[test]
fn emit_llvm_rejects_goto_only_options() {
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--emit-llvm", "--entry", "f", "in.ll"])
        .output()
        .expect("failed to run llvm2cprover");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used with"));
}

#[test]
fn asm_manifest_rejects_fp_groups() {
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--emit-asm-manifest", "--fp-groups", "g.groups", "in.ll"])
        .output()
        .expect("failed to run llvm2cprover");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used with"));
}

#[test]
fn report_records_fp_groups_indirect_candidate_contracts() {
    let input = input_file(
        r#"
declare i32 @modeled_candidate(i32)

define i32 @candidate_model(i32 %x) {
entry:
  %r = add i32 %x, 1
  ret i32 %r
}

define i32 @plain_candidate(i32 %x) {
entry:
  ret i32 %x
}

define i32 @dispatch(i32 (i32)* %fp, i32 %x) {
entry:
  %r = call i32 %fp(i32 %x)
  ret i32 %r
}

define i32 @main(i32 %sel, i32 %x) {
entry:
  %cond = icmp eq i32 %sel, 0
  %fp = select i1 %cond, i32 (i32)* @modeled_candidate, i32 (i32)* @plain_candidate
  %r = call i32 @dispatch(i32 (i32)* %fp, i32 %x)
  ret i32 %r
}
"#,
    );
    let manifest = input.with_extension("toml");
    let groups = input.with_extension("groups");
    let goto = input.with_extension("goto");
    let report = input.with_extension("report.json");
    fs::write(
        &manifest,
        r#"
[functions.modeled_candidate]
model = "candidate_model"
"#,
    )
    .expect("failed to write contract manifest");
    fs::write(
        &groups,
        r#"
[groups]
g = ["dispatch", "modeled_candidate", "plain_candidate"]
"#,
    )
    .expect("failed to write fp-groups manifest");

    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .arg("--input-format=ll")
        .arg("--entry")
        .arg("main")
        .arg("--fp-groups")
        .arg(&groups)
        .arg("--contracts")
        .arg(&manifest)
        .arg("--report")
        .arg(&report)
        .arg("-o")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    fs::remove_file(&input).expect("failed to remove test input");
    fs::remove_file(&manifest).expect("failed to remove contract manifest");
    fs::remove_file(&groups).expect("failed to remove fp-groups manifest");
    let _ = fs::remove_file(&goto);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&report).expect("missing report"))
            .expect("report was not valid JSON");
    fs::remove_file(&report).expect("failed to remove report");

    assert_eq!(report_json["undefined_functions"], serde_json::json!([]));
    assert_eq!(
        report_json["contracts"],
        serde_json::json!([
            {
                "function": "modeled_candidate",
                "reliance": "instrumentation",
                "model": "candidate_model",
                "discharged": false,
            }
        ])
    );
}

#[test]
fn pre_passes_optimize_before_lowering_and_are_reported() {
    let input = input_file(
        r#"
define i64 @f() {
entry:
  %tmp = alloca i64, align 8
  store i64 7, ptr %tmp, align 8
  %v = load i64, ptr %tmp, align 8
  ret i64 %v
}
"#,
    );
    let llvm2cprover = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"));
        command.args(["--input-format", "ll"]);
        command
    };

    // SROA promotes the stack slot, so the emitted module no longer contains it.
    let bitcode = input.with_extension("bc");
    let emit = llvm2cprover()
        .args(["--pre-passes", "sroa", "--emit-llvm", "-o"])
        .arg(&bitcode)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let context = inkwell::context::Context::create();
    let module = inkwell::module::Module::parse_bitcode_from_path(&bitcode, &context)
        .expect("--emit-llvm must write bitcode");
    assert!(!module.print_to_string().to_string().contains("alloca"));

    let goto = input.with_extension("goto");
    let report = input.with_extension("json");
    let translate = llvm2cprover()
        .args(["--pre-passes", "sroa", "--report"])
        .arg(&report)
        .arg("-o")
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    assert!(
        translate.status.success(),
        "{}",
        String::from_utf8_lossy(&translate.stderr)
    );
    let report_json: Value =
        serde_json::from_slice(&fs::read(&report).expect("report written")).expect("report JSON");
    assert_eq!(report_json["pre_passes"], "sroa");

    // An unknown pass fails closed instead of translating the unoptimized module.
    let bogus = llvm2cprover()
        .args(["--pre-passes", "no-such-pass", "-o"])
        .arg(&goto)
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    assert!(!bogus.status.success());
    assert!(String::from_utf8_lossy(&bogus.stderr).contains("unknown pass name"));

    for path in [input, bitcode, goto, report] {
        let _ = fs::remove_file(path);
    }
}

#[test]
fn esbmc_rejects_global_ctors() {
    // ESBMC does not run CBMC constructor functions, so they would be silently skipped.
    let input = input_file(concat!(
        "@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] ",
        "[{ i32, ptr, ptr } { i32 65535, ptr @init, ptr null }]\n",
        "define internal void @init() {\n  ret void\n}\n",
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--esbmc", "-o", "/dev/null"])
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    let _ = fs::remove_file(&input);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("llvm.global_ctors"));
}

#[test]
fn esbmc_rejects_runtime_override() {
    // ESBMC binds its own `memmove` model by name, so the definition would be silently replaced.
    let input = input_file(concat!(
        "define ptr @memmove(ptr %d, ptr %s, i64 %n) {\n  ret ptr %d\n}\n",
        "define i32 @main() {\n",
        "  %r = call ptr @memmove(ptr null, ptr null, i64 0)\n  ret i32 0\n}\n",
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--esbmc", "-o", "/dev/null"])
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    let _ = fs::remove_file(&input);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("`memmove`"));
}

#[test]
fn esbmc_rejects_mm_io_hook() {
    // ESBMC has no MMIO pass, so the hook would never run.
    let input = input_file(concat!(
        "define i8 @__CPROVER_mm_io_r(ptr %a, i32 %s) {\n  ret i8 0\n}\n",
        "define i32 @main() {\n  ret i32 0\n}\n",
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--esbmc", "-o", "/dev/null"])
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    let _ = fs::remove_file(&input);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("`__CPROVER_mm_io_r`"));
}

#[test]
fn entry_cone_skips_undefined_mm_io_hook() {
    // Only a defined hook is kept for CBMC's MMIO pass; a stray weak declaration stays out of the
    // cone, where it would fail closed.
    let input = input_file(concat!(
        "declare extern_weak i8 @__CPROVER_mm_io_r(ptr, i32)\n",
        "define i32 @main() {\n  ret i32 0\n}\n",
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
        .args(["--entry", "main", "-o", "/dev/null"])
        .arg(&input)
        .output()
        .expect("failed to run llvm2cprover");
    let _ = fs::remove_file(&input);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn rejects_invalid_ir_unless_no_verify() {
    // `%x` does not dominate its use: the verifier rejects the module before lowering.
    let input = input_file(concat!(
        "define i32 @main() {\nentry:\n  br i1 true, label %a, label %b\n",
        "a:\n  %x = add i32 1, 2\n  br label %b\n",
        "b:\n  %y = add i32 %x, 0\n  ret i32 0\n}\n",
    ));
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_llvm2cprover"))
            .args(args)
            .args(["-o", "/dev/null"])
            .arg(&input)
            .output()
            .expect("failed to run llvm2cprover")
    };
    let verified = run(&[]);
    let unverified = run(&["--no-verify"]);
    let _ = fs::remove_file(&input);
    assert_eq!(verified.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&verified.stderr).contains("does not dominate all uses"));
    assert!(unverified.status.success());
}
