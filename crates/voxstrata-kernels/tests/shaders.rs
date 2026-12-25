//! The shaders of the workspace as WebGPU takes them: naga accepts a constant expression of NaN
//! or infinity, Tint (Chrome's WebGPU) refuses the shader, and the pipelines made of it draw
//! nothing. Each shader, as the renderer and the kernels make their pipelines of it, is read as
//! wgpu reads it (naga's WGSL front end, which evaluates its constant expressions), and every
//! value left constant is looked at: the literals, the constants and overrides, and the bitcasts
//! of constants. Tint also refuses operators WGSL wants parenthesised which naga reads by
//! precedence (`a | b << 8u`): every shader's text is looked at for them.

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

/// The tokens of WGSL `text` with their lines, its comments left out: words (names and
/// numbers) and operators.
fn tokens(text: &str) -> Vec<(usize, String)> {
    const OPS: [&str; 24] = [
        "<<=", ">>=", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "->", "|=", "&=", "^=", "+=",
        "-=", "*=", "/=", "%=", "++", "--", "::", "..", "=>",
    ];
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut i, mut line) = (Vec::new(), 0, 1);
    while i < chars.len() {
        let c = chars[i];
        let rest: String = chars[i..(i + 3).min(chars.len())].iter().collect();
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if rest.starts_with("//") {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if rest.starts_with("/*") {
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                line += usize::from(chars[i] == '\n');
                i += 1;
            }
            i += 2;
        } else if c.is_alphanumeric()
            || c == '_'
            || c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()
        {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '.')
            {
                i += 1;
            }
            out.push((line, chars[start..i].iter().collect()));
        } else if let Some(op) = OPS.iter().find(|op| rest.starts_with(**op)) {
            out.push((line, (*op).to_owned()));
            i += op.len();
        } else {
            out.push((line, c.to_string()));
            i += 1;
        }
    }
    out
}

/// Where WGSL `text` mixes operators WGSL wants parenthesised (a bitwise operator with any
/// other, `&&` with `||`, a shift with any operator but a comparison or a logical one, two
/// comparisons in a chain): naga reads them by precedence, Tint (Chrome's WebGPU) refuses the
/// shader. By line, with the operators mixed.
fn unparenthesised(text: &str) -> Vec<String> {
    // what takes a template (`var<uniform>`, `vec4<f32>`, `array<u32, 4>`, ...)
    let templated = |w: &str| {
        const NAMES: [&str; 8] = [
            "vec",
            "mat",
            "array",
            "ptr",
            "atomic",
            "bitcast",
            "texture",
            "binding_array",
        ];
        w == "var" || NAMES.iter().any(|p| w.starts_with(p))
    };
    let bitwise = ["|", "&", "^"];
    let binary = [
        "|", "&", "^", "<<", ">>", "+", "-", "*", "/", "%", "<", ">", "<=", ">=", "==", "!=", "&&",
        "||",
    ];
    let mut found = Vec::new();
    // per open bracket: whether a template's, and the binary operators of its expression
    let mut frames: Vec<(bool, Vec<String>)> = vec![(false, Vec::new())];
    let check = |ops: &[String], line: usize, found: &mut Vec<String>| {
        let mixed_bits =
            ops.iter().any(|o| bitwise.contains(&o.as_str())) && ops.iter().any(|o| *o != ops[0]);
        let mixed_logic = ops.iter().any(|o| o == "&&") && ops.iter().any(|o| o == "||");
        // between `&&` and `||`: one comparison at most, and between comparisons a shift's
        // operands are unary (no other operator beside it, nor a second shift)
        let relational = ["<", ">", "<=", ">=", "==", "!="];
        let mut chained = false;
        let mut shifted = false;
        for logical in ops.split(|o| o == "&&" || o == "||") {
            chained |= logical
                .iter()
                .filter(|o| relational.contains(&o.as_str()))
                .count()
                > 1;
            for piece in logical.split(|o| relational.contains(&o.as_str())) {
                shifted |= piece.len() > 1 && piece.iter().any(|o| o == "<<" || o == ">>");
            }
        }
        if mixed_bits || mixed_logic || chained || shifted {
            found.push(format!("line {line}: {}", ops.join(" ")));
        }
    };
    let tokens = tokens(text);
    for (k, (line, t)) in tokens.iter().enumerate() {
        let line = *line;
        let prev = k.checked_sub(1).map(|p| tokens[p].1.as_str());
        let operand_before = prev.is_some_and(|p| {
            p == ")"
                || p == "]"
                || p.chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
        });
        let in_template = frames.last().is_some_and(|f| f.0);
        match t.as_str() {
            "<" if prev.is_some_and(templated) => frames.push((true, Vec::new())),
            ">" | ">>" if in_template => {
                for _ in 0..t.len() {
                    if let Some((_, ops)) = frames.pop_if(|f| f.0) {
                        check(&ops, line, &mut found);
                    }
                }
            }
            "(" | "[" => frames.push((false, Vec::new())),
            ")" | "]" => {
                if frames.len() > 1 {
                    let (_, ops) = frames.pop().unwrap();
                    check(&ops, line, &mut found);
                }
            }
            "," | ";" | "{" | "}" | "=" | ":" | "->" | "|=" | "&=" | "^=" | "+=" | "-=" | "*="
            | "/=" | "%=" | "<<=" | ">>=" => {
                let frame = frames.last_mut().unwrap();
                let ops = std::mem::take(&mut frame.1);
                check(&ops, line, &mut found);
            }
            op if binary.contains(&op) && operand_before => {
                frames.last_mut().unwrap().1.push(op.to_owned());
            }
            _ => {}
        }
    }
    found
}

#[test]
fn every_mixing_wgsl_wants_parenthesised_is_found() {
    for text in [
        "fn f(a: u32, b: u32) -> u32 { return a | b << 8u; }",
        "fn f(a: u32, b: u32) -> vec2<u32> { return vec2<u32>(a | b << 8u, 0u); }",
        "fn f(a: u32, b: u32) -> u32 { return a & b + 1u; }",
        "fn f(a: u32, b: u32) -> u32 { return a | b & 1u; }",
        "fn f(a: bool, b: bool) -> bool { return a && b || a; }",
        "fn f(a: u32) -> bool { return a & 1u == 1u; }",
        "fn f(a: u32, b: u32) -> u32 { return a << b + 1u; }",
        "fn f(a: u32, b: u32) -> u32 { return a + b >> 1u; }",
        "fn f(a: u32, b: u32) -> u32 { return a << b << 1u; }",
        "fn f(a: u32, b: u32) -> u32 { return a * 2u >> b; }",
        "fn f(a: u32, b: u32, c: u32) -> bool { return a < b < c; }",
        "fn f(a: bool, b: bool, c: bool) -> bool { return a == b != c; }",
    ] {
        assert!(!unparenthesised(text).is_empty(), "found in {text:?}");
    }
    for text in [
        "fn f(a: u32, b: u32) -> u32 { return a | (b << 8u) | 1u; }",
        "fn f(a: u32, b: u32) -> u32 { var c = a; c |= 1u << b; return c; }",
        "fn f(a: u32, b: u32) -> bool { return (a & 1u) == 1u && b < a && a > b; }",
        "fn f(p: ptr<function, u32>, a: array<f32, 4>) -> f32 { return a[*p & 3u] - -a[0]; }",
        "fn f(a: u32) -> vec2<f32> { return bitcast<vec2<f32>>(vec2<u32>(a, a >> 1u)); }",
        "fn f(a: f32) -> f32 { return a * 2.0 + 1.0 - a / 3.0; }",
        "fn f(a: u32, b: u32) -> bool { return a << 1u < b; }",
        "fn f(a: u32, b: u32) -> u32 { return (a << b) + (a >> 1u); }",
        "fn f(a: u32, b: u32, c: u32) -> bool { return a < b && b < c && a != c; }",
        "@group(0) @binding(0) var<storage, read_write> v: array<vec4<u32>, 4>;",
        "fn f(a: u32, b: u32) -> bool { return a >> 1u == b && (a & 1u) == 0u; }",
    ] {
        assert!(
            unparenthesised(text).is_empty(),
            "none in {text:?}: {:?}",
            unparenthesised(text)
        );
    }
}

#[test]
fn no_shader_mixes_operators_wgsl_wants_parenthesised() {
    let mut refused = Vec::new();
    for (name, text) in voxstrata_render::shader_sources()
        .into_iter()
        .chain(voxstrata_kernels::shader_sources())
    {
        for what in unparenthesised(&text) {
            refused.push(format!("{name}: {what}"));
        }
    }
    assert!(refused.is_empty(), "parenthesise: {refused:#?}");
}
