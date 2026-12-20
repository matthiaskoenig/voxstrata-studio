//! The shaders of the workspace as WebGPU takes them: naga accepts a constant expression of NaN
//! or infinity, Tint (Chrome's WebGPU) refuses the shader, and the pipelines made of it draw
//! nothing. Each shader, as the renderer and the kernels make their pipelines of it, is read as
//! wgpu reads it (naga's WGSL front end, which evaluates its constant expressions), and every
//! value left constant is looked at: the literals, the constants and overrides, and the bitcasts
//! of constants.

use std::path::{Path, PathBuf};

use naga::{Arena, Expression, Handle, Literal, Module, ScalarKind};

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

/// The module of WGSL `text`, shader `name`'s.
fn module_of(name: &str, text: &str) -> Module {
    naga::front::wgsl::parse_str(text)
        .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(text)))
}

/// The integers of the constant expression `h` of `arena` (a scalar, or a vector's
/// components), `module`'s constants resolved.
fn ints_of(module: &Module, arena: &Arena<Expression>, h: Handle<Expression>) -> Option<Vec<u32>> {
    match &arena[h] {
        Expression::Literal(Literal::U32(b)) => Some(vec![*b]),
        Expression::Literal(Literal::I32(b)) => Some(vec![*b as u32]),
        Expression::Literal(Literal::AbstractInt(b)) => Some(vec![*b as u32]),
        Expression::Constant(c) => ints_of(
            module,
            &module.global_expressions,
            module.constants[*c].init,
        ),
        Expression::Compose { components, .. } => {
            let parts: Option<Vec<Vec<u32>>> = components
                .iter()
                .map(|&c| ints_of(module, arena, c))
                .collect();
            Some(parts?.concat())
        }
        Expression::Splat { size, value } => {
            Some(ints_of(module, arena, *value)?.repeat(*size as usize))
        }
        _ => None,
    }
}

/// The floats of the constant expression `h` of `arena` (a scalar, or a vector's components),
/// `module`'s constants resolved and a bitcast of constant integers to floats made.
fn floats_of(
    module: &Module,
    arena: &Arena<Expression>,
    h: Handle<Expression>,
) -> Option<Vec<f64>> {
    match &arena[h] {
        Expression::Literal(Literal::F32(v)) => Some(vec![f64::from(*v)]),
        Expression::Literal(Literal::F16(v)) => Some(vec![f64::from(f32::from(*v))]),
        Expression::Literal(Literal::F64(v) | Literal::AbstractFloat(v)) => Some(vec![*v]),
        Expression::Constant(c) => floats_of(
            module,
            &module.global_expressions,
            module.constants[*c].init,
        ),
        Expression::Override(o) => {
            let init = module.overrides[*o].init?;
            floats_of(module, &module.global_expressions, init)
        }
        Expression::Compose { components, .. } => {
            let parts: Option<Vec<Vec<f64>>> = components
                .iter()
                .map(|&c| floats_of(module, arena, c))
                .collect();
            Some(parts?.concat())
        }
        Expression::Splat { size, value } => {
            Some(floats_of(module, arena, *value)?.repeat(*size as usize))
        }
        Expression::As {
            expr,
            kind: ScalarKind::Float,
            convert: None,
        } => Some(
            ints_of(module, arena, *expr)?
                .into_iter()
                .map(|b| f64::from(f32::from_bits(b)))
                .collect(),
        ),
        _ => None,
    }
}

/// The constant values of `module` which are NaN or infinite, each said with where it is.
fn non_finite(module: &Module) -> Vec<String> {
    let mut found = Vec::new();
    let mut look = |arena: &Arena<Expression>, at: &str| {
        for (h, _) in arena.iter() {
            if let Some(v) = floats_of(module, arena, h)
                && v.iter().any(|v| !v.is_finite())
            {
                found.push(format!("{at}: {v:?} ({:?})", arena[h]));
            }
        }
    };
    look(&module.global_expressions, "a constant or override");
    for (_, f) in module.functions.iter() {
        look(
            &f.expressions,
            &format!("fn {}", f.name.as_deref().unwrap_or("?")),
        );
    }
    for e in &module.entry_points {
        look(&e.function.expressions, &format!("entry point {}", e.name));
    }
    found
}

/// The shaders of `text`'s module which hold a constant NaN or infinity.
fn refused(text: &str) -> Vec<String> {
    non_finite(&module_of("test", text))
}

#[test]
fn every_spelling_of_a_constant_nan_or_infinity_is_found() {
    for text in [
        "fn f() -> f32 { return bitcast<f32>(0x7fc00000u); }",
        "fn f() -> f32 { return bitcast<f32>(2139095040u); }",
        "const NAN_BITS = 0x7fc00000u;\nfn f() -> f32 { return bitcast<f32>(NAN_BITS); }",
        "fn f() -> vec2<f32> { return bitcast<vec2<f32>>(vec2<u32>(0x7fc00000u, 0u)); }",
        "fn f() -> vec3<f32> { return bitcast<vec3<f32>>(vec3(0xff800000u)); }",
        "fn f() -> f32 { return -bitcast<f32>(0x7f800000u); }",
    ] {
        assert!(!refused(text).is_empty(), "found in {text:?}");
    }
    // made at run time, as Tint takes them
    for text in [
        "fn f() -> f32 { var bits = 0x7fc00000u; return bitcast<f32>(bits); }",
        "fn f() -> f32 { return bitcast<f32>(0x3f800000u); }",
    ] {
        assert!(
            refused(text).is_empty(),
            "none in {text:?}: {:?}",
            refused(text)
        );
    }
}

#[test]
fn no_shader_holds_a_constant_nan_or_infinity() {
    let sources: Vec<(&str, String)> = voxstrata_render::shader_sources()
        .into_iter()
        .chain(voxstrata_kernels::shader_sources())
        .collect();
    // every shader of the workspace is among them
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    shaders(&crates, &mut files);
    assert!(files.len() > 5, "the shaders: {files:?}");
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            sources.iter().any(|(_, s)| s.contains(text.trim())),
            "{} is not among the shaders tested",
            path.display()
        );
    }
    let mut refused = Vec::new();
    for (name, text) in &sources {
        for what in non_finite(&module_of(name, text)) {
            refused.push(format!("{name}: {what}"));
        }
    }
    assert!(refused.is_empty(), "made at run time instead: {refused:#?}");
}
