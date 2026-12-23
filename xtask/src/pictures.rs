//! `cargo xtask pictures`: the tests whose pictures are compared, run on the one rasterizer the
//! pictures are made on (`ci/pictures/Dockerfile`: one Ubuntu, one Mesa), in a container. CI
//! runs it, and so does whoever makes the pictures again (`--update`): a picture then differs
//! from its snapshot only where Studio draws something else.

use std::path::Path;
use std::process::{Command, ExitCode};

/// The name of the image built from `ci/pictures`.
const IMAGE: &str = "voxstrata-studio-pictures";

/// What `cargo xtask pictures` takes.
pub(crate) const USAGE: &str = "pictures [--update] [<arguments of cargo test>...]";

/// The arguments of `docker run` which run `cargo test` with `rest` in the image, the
/// checkout `root` at `/src` and the build in `target` at `/target`, as the user `user`
/// (`uid:gid`: what the tests write, the snapshots too, is theirs).
pub(crate) fn docker_run(
    root: &Path,
    target: &Path,
    user: Option<&str>,
    update: bool,
    rest: &[String],
) -> Vec<String> {
    let mut args: Vec<String> = ["run", "--rm", "--init"].map(str::to_owned).into();
    if let Some(user) = user {
        args.extend(["--user".to_owned(), user.to_owned()]);
    }
    for (from, to) in [(root, "/src"), (target, "/target")] {
        args.extend(["-v".to_owned(), format!("{}:{to}", from.display())]);
    }
    // (the build, the registry and the home are in the target folder: nothing is written
    // into the image)
    for set in [
        "CARGO_TARGET_DIR=/target/build",
        "CARGO_HOME=/target/cargo",
        "HOME=/target/home",
    ] {
        args.extend(["-e".to_owned(), set.to_owned()]);
    }
    if update {
        args.extend(["-e".to_owned(), "UPDATE_SNAPSHOTS=1".to_owned()]);
    }
    args.push(IMAGE.to_owned());
    args.extend(["cargo", "test", "--locked"].map(str::to_owned));
    if rest.is_empty() {
        args.push("--workspace".to_owned());
    }
    args.extend(rest.iter().cloned());
    args
}

/// This user as `uid:gid`, where the system tells.
fn user() -> Option<String> {
    let id = |flag: &str| {
        let out = Command::new("id").arg(flag).output().ok()?;
        let id = String::from_utf8(out.stdout).ok()?.trim().to_owned();
        (out.status.success() && !id.is_empty()).then_some(id)
    };
    Some(format!("{}:{}", id("-u")?, id("-g")?))
}

/// Build the image and run the tests in it; with `--update` the pictures which differ take
/// their snapshots' place.
pub(crate) fn pictures(args: &[String]) -> ExitCode {
    let update = args.iter().any(|a| a == "--update");
    let rest: Vec<String> = args.iter().filter(|a| *a != "--update").cloned().collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the workspace")
        .to_owned();
    let target = crate::web::target_dir().join("pictures");
    for folder in ["build", "cargo", "home"] {
        if let Err(e) = std::fs::create_dir_all(target.join(folder)) {
            eprintln!("{}: {e}", target.join(folder).display());
            return ExitCode::FAILURE;
        }
    }
    let docker = |args: &[String]| match Command::new("docker").args(args).status() {
        Ok(status) => status.success(),
        Err(e) => {
            eprintln!("docker does not run ({e}): the pictures are made in a container");
            false
        }
    };
    let build = ["build", "-q", "-t", IMAGE, "ci/pictures"].map(str::to_owned);
    if !Command::new("docker")
        .args(&build)
        .current_dir(&root)
        .status()
        .is_ok_and(|s| s.success())
    {
        eprintln!(
            "the image of ci/pictures was not built (docker {})",
            build.join(" ")
        );
        return ExitCode::FAILURE;
    }
    if docker(&docker_run(
        &root,
        &target,
        user().as_deref(),
        update,
        &rest,
    )) {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "pictures which differ are beside their snapshots: <name>.new.png, <name>.diff.png"
        );
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tests_run_in_the_image_as_the_user_on_the_checkout() {
        let args = docker_run(
            Path::new("/work/studio"),
            Path::new("/builds/pictures"),
            Some("1000:1000"),
            false,
            &[],
        );
        let line = args.join(" ");
        assert_eq!(
            line,
            "run --rm --init --user 1000:1000 -v /work/studio:/src -v /builds/pictures:/target \
             -e CARGO_TARGET_DIR=/target/build -e CARGO_HOME=/target/cargo -e HOME=/target/home \
             voxstrata-studio-pictures cargo test --locked --workspace"
        );
        // made again: the pictures which differ are written, and only the tests asked for run
        let rest = ["-p".to_owned(), "voxstrata-ui".to_owned()];
        let args = docker_run(Path::new("/s"), Path::new("/t"), None, true, &rest);
        let line = args.join(" ");
        assert!(
            line.contains("-e UPDATE_SNAPSHOTS=1 voxstrata-studio-pictures"),
            "{line}"
        );
        assert!(
            line.ends_with("cargo test --locked -p voxstrata-ui"),
            "{line}"
        );
        assert!(!line.contains("--user"), "{line}");
    }
}
