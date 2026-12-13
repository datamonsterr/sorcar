use std::path::Path;

use super::*;

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn repo_file(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap()
}

#[test]
fn qual_061_pr_title_types_match_commit_lint() {
    assert_eq!(
        pr_title_problems(&repo_file(".github/workflows/pr-title.yml")),
        Vec::<String>::new()
    );
    let drifted = "      with:\n        types: |\n          feat\n          fix\n        requireScope: false\n";
    assert_eq!(pr_title_problems(drifted).len(), 1);
}

#[test]
fn qual_061_pr_title_runs_on_title_edits_with_the_pinned_action() {
    let workflow = repo_file(".github/workflows/pr-title.yml");
    assert!(workflow.contains("types: [opened, reopened, edited, synchronize"));
    assert!(workflow.contains("amannn/action-semantic-pull-request@"));
    assert_eq!(
        workflow_problems("pr-title.yml", &workflow),
        Vec::<String>::new()
    );
}

#[test]
fn qual_062_release_plz_config_is_git_only_with_one_version_group() {
    let members = workspace_members(repo_root()).unwrap();
    assert!(members.contains(&"sorcar-app".to_string()) && members.contains(&"xtask".to_string()));
    assert_eq!(
        release_plz_problems(&repo_file("release-plz.toml"), &members),
        Vec::<String>::new()
    );
}

#[test]
fn qual_062_release_plz_config_rejects_drift() {
    let members = vec!["sorcar-cli".to_string(), "sorcar-new".to_string()];
    let problems = release_plz_problems(&repo_file("release-plz.toml"), &members);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("no [[package]] for workspace member sorcar-new"))
    );
    let published = repo_file("release-plz.toml").replace("git_only = true", "git_only = false");
    assert!(
        release_plz_problems(&published, &members[..1])
            .iter()
            .any(|p| p.contains("git_only"))
    );
}

#[test]
fn qual_063_tag_check_requires_version_and_changelog_section() {
    let changelog = "# Changelog\n\n## [Unreleased]\n\n## [0.2.0](https://x) - 2026-12-12\n";
    assert_eq!(
        check_tag("v0.2.0", "0.2.0", changelog),
        Vec::<String>::new()
    );
    assert_eq!(check_tag("v0.2.1", "0.2.0", changelog).len(), 1);
    assert_eq!(check_tag("0.2.0", "0.2.0", changelog).len(), 1);
    assert_eq!(check_tag("v0.3.0", "0.3.0", changelog).len(), 1);
    assert_eq!(check_tag("v0.3.0", "0.2.0", "").len(), 2);
}

#[test]
fn qual_063_reads_the_workspace_version() {
    assert_eq!(
        workspace_version("[workspace.package]\nversion = \"1.2.3\"\n").unwrap(),
        "1.2.3"
    );
    assert!(workspace_version("[workspace]\n").is_err());
    assert!(workspace_version(&repo_file("Cargo.toml")).is_ok());
}

#[test]
fn qual_063_cli_reports_a_wrong_tag() {
    let err = run(repo_root(), &["--tag".into(), "v0.0.0-nope".into()]).unwrap_err();
    assert!(err.contains("does not match"));
    assert!(run(repo_root(), &[]).is_err());
    assert!(run(repo_root(), &["--tag".into()]).is_err());
}

#[test]
fn qual_064_release_plz_tags_drafts_and_starts_the_release_build() {
    let workflow = repo_file(".github/workflows/release-plz.yml");
    for needle in [
        "branches: [main]",
        "command: release\n",
        "command: release-pr",
        "gh workflow run release.yml",
        "actions: write",
        "cancel-in-progress: false",
    ] {
        assert!(
            workflow.contains(needle),
            "release-plz.yml lacks {needle:?}"
        );
    }
    let release = repo_file(".github/workflows/release.yml");
    assert!(release.contains("workflow_dispatch:"));
    assert!(release.contains("'v[0-9]+.[0-9]+.[0-9]+*'"));
    assert!(release.contains("gh release edit") && release.contains("--draft=false"));
    let upload_host = release
        .find("dist host ${{ needs.plan.outputs.tag-flag }} --steps=upload ")
        .unwrap();
    assert!(
        !release[upload_host
            ..release
                .find("--output-format=json > dist-manifest.json")
                .unwrap()]
            .contains("--steps=release")
    );
    let custom_assets = release.find("gh release upload").unwrap();
    let undraft = release.find("--draft=false").unwrap();
    assert!(upload_host < custom_assets && custom_assets < undraft);
    let plz: toml::Table = toml::from_str(&repo_file("release-plz.toml")).unwrap();
    let tag_package = plz["package"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"].as_str() == Some(TAG_PACKAGE))
        .unwrap();
    assert_eq!(tag_package["git_tag_name"].as_str(), Some("v{{ version }}"));
    assert_eq!(tag_package["git_release_draft"].as_bool(), Some(true));
}

#[test]
fn qual_065_dist_builds_both_binaries_for_five_targets_with_installers() {
    let dist = repo_file("dist-workspace.toml");
    let install = repo_file(".github/scripts/install-dist.sh");
    assert_eq!(dist_problems(&dist, &install), Vec::<String>::new());
    for (package, binary) in DIST_PACKAGES {
        let manifest = repo_file(&format!("crates/{package}/Cargo.toml"));
        assert_eq!(
            dist_package_problems(package, &manifest),
            Vec::<String>::new()
        );
        let bin_name = if package == "sorcar-cli" {
            "name = \"sorcar\""
        } else {
            ""
        };
        assert!(manifest.contains(bin_name), "{package} ships {binary}");
    }
    let no_windows = dist.replace("  \"x86_64-pc-windows-msvc\",\n", "");
    assert!(
        dist_problems(&no_windows, &install)
            .iter()
            .any(|p| p.contains("x86_64-pc-windows-msvc"))
    );
    let no_ps = dist.replace("\"powershell\"", "\"npm\"");
    assert!(
        dist_problems(&no_ps, &install)
            .iter()
            .any(|p| p.contains("powershell"))
    );
    assert!(dist_package_problems("x", "[package]\nname = \"x\"\n").len() == 2);
}

#[test]
fn qual_066_bundle_workflow_builds_every_format() {
    let workflow = repo_file(".github/workflows/release-bundles.yml");
    assert_eq!(bundle_workflow_problems(&workflow), Vec::<String>::new());
    assert_eq!(
        bundle_workflow_problems(&workflow.replace("formats: wix", "formats: nsis")).len(),
        1
    );
    let packager = repo_file("packaging/packager.toml");
    assert_eq!(
        packager_problems(&packager, &repo_root().join("packaging")),
        Vec::<String>::new()
    );
    let pinned = format!("{packager}version = \"1.0.0\"\n");
    assert_eq!(
        packager_problems(&pinned, &repo_root().join("packaging")).len(),
        1
    );
}

#[test]
fn qual_066_bundle_config_adds_version_paths_and_absolute_icons() {
    let dir = tempfile::tempdir().unwrap();
    let json = packager_json(
        &repo_file("packaging/packager.toml"),
        "0.4.0",
        &repo_root().join("packaging"),
        &dir.path().join("bin"),
        &dir.path().join("out"),
    )
    .unwrap();
    assert_eq!(json["version"], "0.4.0");
    assert_eq!(json["name"], "sorcar-app");
    assert_eq!(
        json["out-dir"],
        dir.path().join("out").display().to_string()
    );
    for icon in json["icons"].as_array().unwrap() {
        assert!(Path::new(icon.as_str().unwrap()).is_file(), "{icon}");
    }
    let out = dir.path().join("out");
    bundle_config(
        repo_root(),
        &[
            "--binaries-dir".into(),
            "target/release".into(),
            "--out-dir".into(),
            out.display().to_string(),
        ],
    )
    .unwrap();
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("packager.json")).unwrap()).unwrap();
    assert_eq!(
        written["binaries-dir"],
        repo_root().join("target/release").display().to_string()
    );
    assert!(bundle_config(repo_root(), &["--out-dir".into()]).is_err());
}

#[test]
fn qual_067_dry_run_covers_every_release_file() {
    let workflow = repo_file(".github/workflows/release-dry-run.yml");
    assert_eq!(dry_run_problems(&workflow), Vec::<String>::new());
    let narrowed = workflow.replace("      - release-plz.toml\n", "");
    assert_eq!(
        dry_run_problems(&narrowed),
        vec!["release-dry-run.yml: paths must include release-plz.toml".to_string()]
    );
}

#[test]
fn qual_069_cargo_toml_declares_the_dist_profile() {
    let cargo = repo_file("Cargo.toml");
    assert_eq!(dist_profile_problems(&cargo), Vec::<String>::new());
    let missing = cargo.replace(
        "[profile.dist]\ninherits = \"release\"\nlto = \"thin\"\n",
        "",
    );
    assert_ne!(missing, cargo);
    let problems = dist_profile_problems(&missing);
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("[profile.dist] is missing"),
        "{problems:?}"
    );
    let wrong = cargo.replace(
        "[profile.dist]\ninherits = \"release\"",
        "[profile.dist]\ninherits = \"dev\"",
    );
    assert_eq!(
        dist_profile_problems(&wrong),
        vec!["Cargo.toml: [profile.dist] must set inherits = \"release\"".to_string()]
    );
}

#[test]
fn qual_069_dry_run_builds_the_linux_dist_archives() {
    let workflow = repo_file(".github/workflows/release-dry-run.yml");
    assert_eq!(dry_run_problems(&workflow), Vec::<String>::new());
    let plan_only = workflow.replace(
        "--artifacts=local --target=x86_64-unknown-linux-gnu",
        "--artifacts=local",
    );
    assert_eq!(
        dry_run_problems(&plan_only),
        vec![
            "release-dry-run.yml: must run `--artifacts=local --target=x86_64-unknown-linux-gnu`"
                .to_string()
        ]
    );
}

#[test]
fn qual_068_release_workflows_are_pinned_and_time_limited() {
    for name in WORKFLOWS {
        let workflow = repo_file(&format!(".github/workflows/{name}"));
        assert_eq!(
            workflow_problems(name, &workflow),
            Vec::<String>::new(),
            "{name}"
        );
    }
    let bad = "jobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v6\n  b:\n    uses: ./.github/workflows/x.yml\n";
    let problems = workflow_problems("x.yml", bad);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("x.yml:5"));
    assert!(problems[1].contains("job `a`"));
}

#[test]
fn qual_068_dist_install_script_matches_the_dist_version() {
    let dist = repo_file("dist-workspace.toml");
    let stale = repo_file(".github/scripts/install-dist.sh")
        .replace("DIST_VERSION=\"0.34.0\"", "DIST_VERSION=\"0.33.0\"");
    assert!(
        dist_problems(&dist, &stale)
            .iter()
            .any(|p| p.contains("dist version mismatch"))
    );
}

#[test]
fn qual_068_whole_release_config_is_consistent() {
    assert_eq!(check_config(repo_root()), Vec::<String>::new());
    assert!(run(repo_root(), &["--config".into()]).is_ok());
}
