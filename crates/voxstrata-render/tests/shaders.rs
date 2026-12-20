//! The shaders of the workspace as WebGPU takes them: naga accepts a constant expression of NaN
//! or infinity, Tint (Chrome's WebGPU) refuses the shader, and the pipelines made of it draw
//! nothing.

use std::path::{Path, PathBuf};

/// The `.wgsl` files below `dir`.
fn shaders(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            shaders(&path, found);
        } else if path.extension().is_some_and(|e| e == "wgsl") {
            found.push(path);
        }
    }
}

#[test]
fn no_shader_holds_a_constant_nan_or_infinity() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    shaders(&crates, &mut found);
    assert!(found.len() > 5, "the shaders: {found:?}");
    let mut refused = Vec::new();
    for path in &found {
        let text = std::fs::read_to_string(path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let Some(at) = line.find("bitcast<f32>(0x") else {
                continue;
            };
            let hex: String = line[at + "bitcast<f32>(0x".len()..]
                .chars()
                .take_while(char::is_ascii_hexdigit)
                .collect();
            let bits = u32::from_str_radix(&hex, 16).unwrap();
            if !f32::from_bits(bits).is_finite() {
                refused.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(refused.is_empty(), "made at run time instead: {refused:#?}");
}
