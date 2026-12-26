//! The direction of the dependencies between the workspace crates.
//!
//! The renderer is a library for others: it must not depend on any crate of this workspace, and
//! every other crate may depend only on the crates below it (design, "Crates").

/// The workspace crates each crate may depend on (normal and build dependencies; dev-dependencies
/// are free).
pub const ALLOWED: &[(&str, &[&str])] = &[
    ("voxstrata-render", &[]),
    // the static host of the web build and of the tests' HTTP stores
    ("voxstrata-devhost", &[]),
    (
        "voxstrata-io",
        &["voxstrata-data", "voxstrata-render", "voxstrata-devhost"],
    ),
    ("voxstrata-kernels", &["voxstrata-render"]),
    ("voxstrata-data", &["voxstrata-render"]),
    (
        "voxstrata-pipeline",
        &["voxstrata-data", "voxstrata-kernels", "voxstrata-render"],
    ),
    (
        "voxstrata-doc",
        &["voxstrata-data", "voxstrata-pipeline", "voxstrata-render"],
    ),
    ("voxstrata-compute", &["voxstrata-doc", "voxstrata-data"]),
    ("voxstrata-ui", &[]),
    (
        "voxstrata-studio",
        &[
            "voxstrata-render",
            "voxstrata-kernels",
            "voxstrata-data",
            "voxstrata-io",
            "voxstrata-pipeline",
            "voxstrata-doc",
            "voxstrata-compute",
            "voxstrata-ui",
            // its exports call the headless library (design, "Deployment modes")
            "voxstrata-batch",
        ],
    ),
    // the headless binary: never the window's crates (voxstrata-ui, voxstrata-studio)
    (
        "voxstrata-batch",
        &[
            "voxstrata-render",
            "voxstrata-kernels",
            "voxstrata-data",
            "voxstrata-io",
            "voxstrata-pipeline",
            "voxstrata-doc",
        ],
    ),
    (
        "voxstrata-studio-web",
        &["voxstrata-studio", "voxstrata-render", "voxstrata-ui"],
    ),
    ("xtask", &["voxstrata-devhost"]),
];

/// The violations in `cargo metadata --no-deps` output: one line per forbidden edge, then one per
/// workspace crate missing from [`ALLOWED`].
pub fn violations(metadata: &serde_json::Value) -> Vec<String> {
    let packages = metadata["packages"].as_array().cloned().unwrap_or_default();
    let members: Vec<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();
    let mut edges = Vec::new();
    let mut unknown = Vec::new();
    for package in &packages {
        let name = package["name"].as_str().unwrap_or_default();
        let Some((_, allowed)) = ALLOWED.iter().find(|(n, _)| *n == name) else {
            unknown.push(format!("{name} is not in the allowed table"));
            continue;
        };
        for dep in package["dependencies"].as_array().into_iter().flatten() {
            let dep_name = dep["name"].as_str().unwrap_or_default();
            let dev = dep["kind"].as_str() == Some("dev");
            if !dev && members.contains(&dep_name) && !allowed.contains(&dep_name) {
                edges.push(format!("{name} -> {dep_name}"));
            }
        }
    }
    edges.extend(unknown);
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `cargo build` at the root builds every crate but the stand-ins of the tests, whose programs
    /// (fake-voxstrata, fake-compose) are not to lie in a release directory.
    #[test]
    fn the_root_builds_every_crate_but_the_tests_stand_ins() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        let list = manifest.split("default-members = [").nth(1).unwrap();
        let list = list.split(']').next().unwrap();
        let mut listed: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        listed.sort_unstable();
        let mut crates: Vec<String> = std::fs::read_dir(root.join("crates"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != "voxstrata-devhost")
            .map(|name| format!("crates/{name}"))
            .collect();
        crates.sort_unstable();
        assert_eq!(listed, crates);
    }

    fn package(name: &str, deps: &[(&str, Option<&str>)]) -> serde_json::Value {
        let deps: Vec<_> = deps
            .iter()
            .map(|(n, kind)| json!({"name": n, "kind": kind, "path": format!("/w/crates/{n}")}))
            .collect();
        json!({"name": name, "dependencies": deps})
    }

    fn metadata(packages: Vec<serde_json::Value>) -> serde_json::Value {
        json!({"packages": packages})
    }

    #[test]
    fn the_renderer_may_depend_on_no_workspace_crate() {
        let m = metadata(vec![
            package("voxstrata-render", &[("voxstrata-data", None)]),
            package("voxstrata-data", &[]),
        ]);
        assert_eq!(
            violations(&m),
            vec!["voxstrata-render -> voxstrata-data".to_string()]
        );
    }

    #[test]
    fn allowed_edges_and_dev_dependencies_pass() {
        let m = metadata(vec![
            package("voxstrata-render", &[("voxstrata-studio", Some("dev"))]),
            package("voxstrata-data", &[("voxstrata-render", None)]),
            package(
                "voxstrata-studio",
                &[("voxstrata-ui", None), ("voxstrata-io", None)],
            ),
            package("voxstrata-ui", &[]),
            package("voxstrata-io", &[]),
        ]);
        assert!(violations(&m).is_empty(), "{:?}", violations(&m));
    }

    #[test]
    fn upward_and_unknown_crates_fail() {
        let m = metadata(vec![
            package("voxstrata-ui", &[("voxstrata-doc", None)]),
            package("voxstrata-doc", &[]),
            package("voxstrata-new", &[]),
        ]);
        assert_eq!(
            violations(&m),
            vec![
                "voxstrata-ui -> voxstrata-doc".to_string(),
                "voxstrata-new is not in the allowed table".to_string(),
            ]
        );
    }
}
