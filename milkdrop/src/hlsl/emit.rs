//! WGSL emission with lightweight type inference. HLSL's implicit
//! scalar↔vector promotion and int→float coercion become explicit here;
//! `mul`/matrix conventions rely on the uniform matrices being uploaded
//! row-major and read column-major (i.e. transposed), so `mul(a, b)` is
//! always emitted as `(b * a)` and both indexing and constructors stay
//! argument-identical.

use std::collections::HashMap;

use super::parse::{Expr, FnDef, Shader, Stmt, Ty};

/// What a name in scope is bound to: a scalar/vector/matrix variable, or a
/// fixed-size array (`float w[4]`) usable only through indexing.
#[derive(Clone, Copy)]
enum Bind {
    Var(Ty),
    Arr(Ty),
}

fn wgsl_ty(ty: Ty) -> &'static str {
    match ty {
        Ty::Float => "f32",
        Ty::Vec2 => "vec2f",
        Ty::Vec3 => "vec3f",
        Ty::Vec4 => "vec4f",
        Ty::Int => "i32",
        Ty::Bool => "bool",
        Ty::Mat2 => "mat2x2f",
        Ty::Mat3 => "mat3x3f",
        Ty::Mat4 => "mat4x4f",
        Ty::Mat2x3 => "mat2x3f",
    }
}

/// Include-file identifiers → (WGSL expression, type).
fn builtin_ident(name: &str) -> Option<(String, Ty)> {
    use Ty::*;
    let named = |s: &str, t: Ty| Some((s.to_string(), t));
    match name {
        "time" => named("U.c2.x", Float),
        "fps" => named("U.c2.y", Float),
        "frame" => named("U.c2.z", Float),
        "progress" => named("U.c2.w", Float),
        "bass" => named("U.c3.x", Float),
        "mid" => named("U.c3.y", Float),
        "treb" => named("U.c3.z", Float),
        "vol" => named("U.c3.w", Float),
        "bass_att" => named("U.c4.x", Float),
        "mid_att" => named("U.c4.y", Float),
        "treb_att" => named("U.c4.z", Float),
        "vol_att" => named("U.c4.w", Float),
        "blur1_min" => named("U.c6.z", Float),
        "blur1_max" => named("U.c6.w", Float),
        "blur2_min" => named("U.c13.x", Float),
        "blur2_max" => named("U.c13.y", Float),
        "blur3_min" => named("U.c13.z", Float),
        "blur3_max" => named("U.c13.w", Float),
        "mip_x" => named("U.c12.x", Float),
        "mip_y" => named("U.c12.y", Float),
        "mip_avg" => named("U.c12.z", Float),
        "mip_xy" => named("U.c12.xy", Vec2),
        "aspect" => named("U.c0", Vec4),
        "texsize" => named("U.c7", Vec4),
        "roam_cos" => named("U.c8", Vec4),
        "roam_sin" => named("U.c9", Vec4),
        "slow_roam_cos" => named("U.c10", Vec4),
        "slow_roam_sin" => named("U.c11", Vec4),
        "rand_frame" => named("U.rand_frame", Vec4),
        "rand_preset" => named("U.rand_preset", Vec4),
        "M_PI" => named("3.14159265359", Float),
        // note: the original's M_PI_2 is 2π, not π/2.
        "M_PI_2" => named("6.28318530718", Float),
        "M_INV_PI_2" => named("0.159154943091895", Float),
        _ => {
            if let Some(rest) = name.strip_prefix('q')
                && let Ok(n) = rest.parse::<u32>()
                && (1..=32).contains(&n)
            {
                let bank = (n - 1) / 4;
                let comp = ["x", "y", "z", "w"][((n - 1) % 4) as usize];
                let banks = ["qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh"];
                return Some((format!("U.{}.{comp}", banks[bank as usize]), Float));
            }
            if let Some(rest) = name.strip_prefix("_q")
                && rest.len() == 1
                && ("a"..="h").contains(&rest)
            {
                return Some((format!("U.q{rest}"), Vec4));
            }
            if let Some(rest) = name.strip_prefix("_c")
                && let Ok(n) = rest.parse::<u32>()
                && n <= 13
            {
                return Some((format!("U.c{n}"), Vec4));
            }
            if let Some(rest) = name.strip_prefix("texsize_") {
                let known = [
                    "noise_lq",
                    "noise_lq_lite",
                    "noise_mq",
                    "noise_hq",
                    "noisevol_lq",
                    "noisevol_hq",
                ];
                if known.contains(&rest) {
                    return Some((format!("U.ts_{rest}"), Vec4));
                }
            }
            if let Some(suffix) = name.strip_prefix("rot_") {
                let known = [
                    "s1", "s2", "s3", "s4", "d1", "d2", "d3", "d4", "f1", "f2", "f3", "f4", "vf1",
                    "vf2", "vf3", "vf4", "uf1", "uf2", "uf3", "uf4", "rand1", "rand2", "rand3",
                    "rand4",
                ];
                if known.contains(&suffix) {
                    return Some((format!("U.{name}"), Mat4));
                }
            }
            None
        }
    }
}

/// Split a lowercased sampler root into (sampler mode, texture name): the
/// optional two-letter filtered/point × clamp/wrap prefix (the original also
/// accepts the reversed spellings, e.g. `WF_` for `FW_`) and the rest.
fn sampler_mode(lower: &str) -> (Option<&'static str>, String) {
    match lower.split_once('_') {
        Some(("fc" | "cf", t)) => (Some("s_fc"), t.to_string()),
        Some(("pc" | "cp", t)) => (Some("s_pc"), t.to_string()),
        Some(("fw" | "wf", t)) => (Some("s_fw"), t.to_string()),
        Some(("pw" | "wp", t)) => (Some("s_pw"), t.to_string()),
        _ => (None, lower.to_string()),
    }
}

/// `tex2D`/`tex3D` built-in sampler name → (texture global, sampler global,
/// coord lanes). Names follow `sampler_[fc|pc|fw|pw_]<texture>`. Defaults:
/// main/blur clamp+filtered, noise wrap+filtered. Anything else is a custom
/// preset texture, handled by [`Emitter::custom_tex`].
fn sampler_helper(name: &str) -> Option<(&'static str, &'static str, u8)> {
    let rest = name.strip_prefix("sampler_")?;
    let lower = rest.to_ascii_lowercase();
    let (mode, tex) = sampler_mode(&lower);
    let (tex_global, default_smp, lanes): (&'static str, &'static str, u8) = match tex.as_str() {
        "main" => ("t_main", "s_fc", 2),
        "noise_lq" => ("t_noise_lq", "s_fw", 2),
        "noise_lq_lite" => ("t_noise_lq_lite", "s_fw", 2),
        "noise_mq" => ("t_noise_mq", "s_fw", 2),
        "noise_hq" => ("t_noise_hq", "s_fw", 2),
        "noisevol_lq" => ("t_noisevol_lq", "s_fw", 3),
        "noisevol_hq" => ("t_noisevol_hq", "s_fw", 3),
        "blur1" => ("t_blur1", "s_fc", 2),
        "blur2" => ("t_blur2", "s_fc", 2),
        "blur3" => ("t_blur3", "s_fc", 2),
        _ => return None,
    };
    Some((tex_global, mode.unwrap_or(default_smp), lanes))
}

/// Normalize a custom-texture root: `rand00`..`rand15` (with an optional
/// `_prefix` filename filter) are the original's random-texture slots.
fn split_rand(root: &str) -> (String, Option<String>) {
    let is_rand = root.len() >= 6
        && root.starts_with("rand")
        && root[4..6].chars().all(|c| c.is_ascii_digit())
        && matches!(root.as_bytes().get(6), None | Some(b'_'))
        && root[4..6].parse::<u32>().is_ok_and(|n| n <= 15);
    if is_rand {
        let prefix = root.get(7..).filter(|p| !p.is_empty()).map(String::from);
        (root[..6].to_string(), prefix)
    } else {
        (root.to_string(), None)
    }
}

/// Component-wise intrinsics that keep their name (result = widest arg).
const SAME_NAME: &[&str] = &[
    "abs",
    "acos",
    "asin",
    "atan",
    "atan2",
    "ceil",
    "clamp",
    "cos",
    "cosh",
    "degrees",
    "exp",
    "exp2",
    "floor",
    "log",
    "log2",
    "max",
    "min",
    "pow",
    "radians",
    "round",
    "saturate",
    "sign",
    "sin",
    "sinh",
    "smoothstep",
    "sqrt",
    "step",
    "tan",
    "tanh",
    "trunc",
];

/// The written variable at the root of an assignment target.
fn assign_root(e: &Expr) -> Option<String> {
    match e {
        Expr::Ident(n) => Some(n.clone()),
        Expr::Member(b, _) | Expr::Index(b, _) => assign_root(b),
        _ => None,
    }
}

/// WGSL keywords/builtins and header globals a preset variable must not
/// shadow (renamed on declaration).
fn is_reserved(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "mod",
        "loop",
        "let",
        "var",
        "const",
        "fn",
        "break",
        "continue",
        "return",
        "switch",
        "case",
        "default",
        "struct",
        "discard",
        "enable",
        "override",
        "ptr",
        "ref",
        "alias",
        "bitcast",
        "true",
        "false",
        "while",
        "for",
        "if",
        "else",
        "fract",
        "mix",
        "select",
        "filter",
        "final",
        "private",
        "function",
        "workgroup",
        "uniform",
        "storage",
        "sample",
        "f32",
        "i32",
        "u32",
        "f16",
        "bool",
        "vec2",
        "vec3",
        "vec4",
        "vec2f",
        "vec3f",
        "vec4f",
        "mat2x2f",
        "mat3x3f",
        "mat4x4f",
        "U",
        "t_main",
        "s_fc",
        "s_pc",
        "s_fw",
        "s_pw",
        "lum",
        "in",
        "out",
        "xn",
        "yu",
        "yfrac",
    ];
    RESERVED.contains(&name)
        || name == "CT"
        || name.starts_with("t_cust")
        || name.starts_with("t_noise")
        || name.starts_with("t_blur")
        || name.starts_with("t_noisevol")
        || name.starts_with("get_blur")
        || name.starts_with("tex_")
        || name.starts_with("fn_")
        || name.starts_with("p_")
        || name.starts_with("_swz")
        || name.starts_with("texture")
}

pub struct Emitter {
    /// name → (WGSL name, binding). The WGSL name differs when a preset
    /// redeclares a variable in the same scope (renamed to `name__N`).
    scopes: Vec<HashMap<String, (String, Bind)>>,
    fns: HashMap<String, (Vec<Ty>, Ty)>,
    /// Include-file uniforms the preset has *written* (fxc treats constants
    /// as mutable globals) — reads after the first write use the local copy.
    materialized: HashMap<String, (String, Ty)>,
    /// Custom textures referenced so far (index = group-1 binding − 1);
    /// seeded by the caller so a preset's warp and comp shaders share it.
    texs: Vec<super::TexRef>,
    tmp: u32,
}

type EResult = Result<(String, Ty), String>;

impl Emitter {
    pub fn new_with_textures(texs: Vec<super::TexRef>) -> Self {
        let mut base = HashMap::new();
        // Wrapper-provided locals.
        for (n, t) in [
            ("uv", Ty::Vec2),
            ("uv_orig", Ty::Vec2),
            ("rad", Ty::Float),
            ("ang", Ty::Float),
            ("ret", Ty::Vec3),
            ("hue_shader", Ty::Vec3),
        ] {
            base.insert(n.to_string(), (n.to_string(), Bind::Var(t)));
        }
        Self {
            scopes: vec![base],
            fns: HashMap::new(),
            materialized: HashMap::new(),
            texs,
            tmp: 0,
        }
    }

    pub fn take_textures(&mut self) -> Vec<super::TexRef> {
        std::mem::take(&mut self.texs)
    }

    /// Register (or find) the custom texture `root` and return its index.
    /// The first-seen rand-prefix filter wins, like the original's one-slot
    /// `RandTexName` table.
    fn custom_tex(&mut self, root: &str, rand_prefix: Option<String>) -> Result<usize, String> {
        if let Some(i) = self.texs.iter().position(|t| t.root == root) {
            return Ok(i);
        }
        if self.texs.len() >= super::MAX_CUSTOM_TEXS {
            return Err(format!(
                "too many custom textures (max {})",
                super::MAX_CUSTOM_TEXS
            ));
        }
        self.texs.push(super::TexRef {
            root: root.to_string(),
            rand_prefix,
        });
        Ok(self.texs.len() - 1)
    }

    fn lookup(&self, name: &str) -> Option<(String, Bind)> {
        self.scopes.iter().rev().find_map(|s| s.get(name).cloned())
    }

    /// Bind `name`, returning the WGSL name — renamed when the preset
    /// redeclares an existing variable in the same scope (fxc tolerated it).
    fn declare(&mut self, name: &str, ty: Ty) -> String {
        self.declare_bind(name, Bind::Var(ty))
    }

    fn declare_bind(&mut self, name: &str, bind: Bind) -> String {
        let taken = self.scopes.last().unwrap().contains_key(name) || is_reserved(name);
        let wgsl = if taken {
            self.tmp += 1;
            format!("{name}__{}", self.tmp)
        } else {
            name.to_string()
        };
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), (wgsl.clone(), bind));
        wgsl
    }

    /// Coerce `expr` from `from` to `to` (int→float, scalar→vector splat).
    fn coerce(&self, expr: String, from: Ty, to: Ty) -> Result<String, String> {
        if from == to {
            return Ok(expr);
        }
        match (from, to) {
            // HLSL bools act as 0/1 in arithmetic.
            (Ty::Bool, Ty::Float) => Ok(format!("f32({expr})")),
            (Ty::Bool, Ty::Vec2 | Ty::Vec3 | Ty::Vec4) => {
                Ok(format!("{}(f32({expr}))", wgsl_ty(to)))
            }
            (Ty::Bool, Ty::Int) => Ok(format!("i32({expr})")),
            (Ty::Int, Ty::Float) => {
                if expr.chars().all(|c| c.is_ascii_digit()) {
                    Ok(format!("{expr}.0"))
                } else {
                    Ok(format!("f32({expr})"))
                }
            }
            (Ty::Float, Ty::Int) => Ok(format!("i32({expr})")),
            (Ty::Float, Ty::Vec2 | Ty::Vec3 | Ty::Vec4) => Ok(format!("{}({expr})", wgsl_ty(to))),
            (Ty::Int, Ty::Vec2 | Ty::Vec3 | Ty::Vec4) => {
                let f = self.coerce(expr, Ty::Int, Ty::Float)?;
                Ok(format!("{}({f})", wgsl_ty(to)))
            }
            // HLSL implicit truncation (vec4 → vec3 → vec2 → float).
            (Ty::Vec2 | Ty::Vec3 | Ty::Vec4, _)
                if to.lanes().zip(from.lanes()).is_some_and(|(t, f)| t < f) =>
            {
                let sw = &"xyzw"[..to.lanes().unwrap() as usize];
                Ok(format!("({expr}).{sw}"))
            }
            _ => Err(format!("cannot coerce {from:?} to {to:?}")),
        }
    }

    /// Coerce a condition to bool — HLSL truth-tests numeric scalars
    /// against zero (`if (mask)`).
    fn condition(&self, expr: String, ty: Ty) -> Result<String, String> {
        match ty {
            Ty::Bool => Ok(expr),
            Ty::Float => Ok(format!("(({expr}) != 0.0)")),
            Ty::Int => Ok(format!("(({expr}) != 0)")),
            _ => Err("condition must be a bool or scalar".into()),
        }
    }

    /// The common type of two operands under HLSL promotion.
    fn common(a: Ty, b: Ty) -> Result<Ty, String> {
        if a == b {
            return Ok(a);
        }
        // Bools act as 0/1 scalars when mixed into arithmetic.
        if a == Ty::Bool {
            return Self::common(Ty::Float, b);
        }
        if b == Ty::Bool {
            return Self::common(a, Ty::Float);
        }
        let (la, lb) = (a.lanes(), b.lanes());
        match (la, lb) {
            (Some(1), Some(1)) => Ok(Ty::Float), // int/float mix
            (Some(1), Some(_)) => Ok(b),
            (Some(_), Some(1)) => Ok(a),
            // HLSL implicitly truncates to the narrower vector.
            (Some(x), Some(y)) => Ok(Ty::vec_of(x.min(y))),
            _ => Err(format!("incompatible types {a:?} and {b:?}")),
        }
    }

    fn expr(&mut self, e: &Expr) -> EResult {
        match e {
            Expr::Num { text, is_float } => {
                if *is_float {
                    let t = if text.contains('.') || text.contains('e') || text.contains('E') {
                        text.clone()
                    } else {
                        format!("{text}.0")
                    };
                    Ok((t, Ty::Float))
                } else {
                    Ok((text.clone(), Ty::Int))
                }
            }
            Expr::Ident(name) => {
                if let Some((wgsl, bind)) = self.lookup(name) {
                    match bind {
                        Bind::Var(ty) => Ok((wgsl, ty)),
                        Bind::Arr(..) => Err(format!("array {name:?} used without an index")),
                    }
                } else if let Some(hit) = self.materialized.get(name) {
                    Ok(hit.clone())
                } else if let Some(hit) = builtin_ident(name) {
                    Ok(hit)
                } else if let Some(rest) = name.strip_prefix("texsize_") {
                    // Custom-texture texsize (w, h, 1/w, 1/h) from the CT
                    // uniform array in group 1. Rand slots resolve by slot,
                    // prefix or not (the original's RandTexName table).
                    let (root, rand_prefix) = split_rand(&rest.to_ascii_lowercase());
                    let i = self.custom_tex(&root, rand_prefix)?;
                    Ok((format!("CT[{i}]"), Ty::Vec4))
                } else {
                    Err(format!("unknown identifier {name:?}"))
                }
            }
            Expr::Member(base, m) => {
                let (bs, bt) = self.expr(base)?;
                let lanes = m.len() as u8;
                if !(1..=4).contains(&lanes)
                    || !m.chars().all(|c| "xyzw".contains(c) || "rgba".contains(c))
                {
                    return Err(format!("unsupported member .{m}"));
                }
                if bt.lanes().is_none_or(|l| l < 2) {
                    // HLSL allows scalar.x / scalar.xxx (identity / splat).
                    if bt.lanes() == Some(1) && m.chars().all(|c| c == 'x' || c == 'r') {
                        return if lanes == 1 {
                            Ok((bs, bt))
                        } else {
                            let f = self.coerce(bs, bt, Ty::Float)?;
                            Ok((
                                format!("{}({f})", wgsl_ty(Ty::vec_of(lanes))),
                                Ty::vec_of(lanes),
                            ))
                        };
                    }
                    return Err(format!("swizzle .{m} on non-vector {bt:?}"));
                }
                Ok((format!("{bs}.{m}"), Ty::vec_of(lanes)))
            }
            Expr::Index(base, idx) => {
                // Array element access: `w[i]` on a declared `float w[4]`.
                if let Expr::Ident(n) = &**base
                    && let Some((wgsl, Bind::Arr(elem))) = self.lookup(n)
                {
                    let (is, it) = self.expr(idx)?;
                    let is = self.coerce(is, it, Ty::Int)?;
                    return Ok((format!("{wgsl}[{is}]"), elem));
                }
                let (bs, bt) = self.expr(base)?;
                let (is, it) = self.expr(idx)?;
                let is = self.coerce(is, it, Ty::Int)?;
                let out = match bt {
                    Ty::Mat2 => Ty::Vec2,
                    Ty::Mat3 | Ty::Mat2x3 => Ty::Vec3,
                    Ty::Mat4 => Ty::Vec4,
                    Ty::Vec2 | Ty::Vec3 | Ty::Vec4 => Ty::Float,
                    _ => return Err("indexing a scalar".into()),
                };
                Ok((format!("{bs}[{is}]"), out))
            }
            Expr::Unary(op, inner) => {
                let (s, t) = self.expr(inner)?;
                if *op == "-" && t == Ty::Bool {
                    // -(a > b): the comparison acts as 0/1.
                    let s = self.coerce(s, Ty::Bool, Ty::Float)?;
                    return Ok((format!("-({s})"), Ty::Float));
                }
                if *op == "-" && matches!(t, Ty::Mat2 | Ty::Mat3 | Ty::Mat4 | Ty::Mat2x3) {
                    // WGSL has no unary minus on matrices.
                    return Ok((format!("(({s}) * -1.0)"), t));
                }
                if *op == "!" && t != Ty::Bool {
                    // HLSL !x on a number tests against zero.
                    if t.lanes() != Some(1) {
                        return Err("! on a vector is not supported".into());
                    }
                    let zero = if t == Ty::Int { "0" } else { "0.0" };
                    return Ok((format!("(({s}) == {zero})"), Ty::Bool));
                }
                Ok((format!("{op}({s})"), t))
            }
            Expr::Cast(ty, inner) => {
                let (s, t) = self.expr(inner)?;
                Ok((self.coerce(s, t, *ty)?, *ty))
            }
            Expr::Binary(op, a, b) => self.binary(op, a, b),
            Expr::Ternary(c, a, b) => {
                let (cs, ct) = self.expr(c)?;
                let cs = self.condition(cs, ct)?;
                let (as_, at) = self.expr(a)?;
                let (bs, bt) = self.expr(b)?;
                let common = Self::common(at, bt)?;
                let as_ = self.coerce(as_, at, common)?;
                let bs = self.coerce(bs, bt, common)?;
                Ok((format!("select({bs}, {as_}, {cs})"), common))
            }
            Expr::Call(name, args) => self.call(name, args),
        }
    }

    fn binary(&mut self, op: &str, a: &Expr, b: &Expr) -> EResult {
        let (as_, at) = self.expr(a)?;
        let (bs, bt) = self.expr(b)?;
        match op {
            "&&" | "||" => {
                if at != Ty::Bool || bt != Ty::Bool {
                    return Err(format!("{op} needs bools"));
                }
                Ok((format!("(({as_}) {op} ({bs}))"), Ty::Bool))
            }
            "==" | "!=" | "<" | ">" | "<=" | ">=" => {
                let common = Self::common(at, bt)?;
                let as_ = self.coerce(as_, at, common)?;
                let bs = self.coerce(bs, bt, common)?;
                if common.lanes().is_some_and(|l| l > 1) {
                    // Vector comparisons act as component-wise 0/1 masks in
                    // HLSL arithmetic; convert the WGSL bool vector to float.
                    return Ok((format!("{}(({as_}) {op} ({bs}))", wgsl_ty(common)), common));
                }
                Ok((format!("(({as_}) {op} ({bs}))"), Ty::Bool))
            }
            _ => {
                // Arithmetic. WGSL natively allows vector⊙scalar for
                // + - * / %, and matrix*vector — only int/float mixes coerce.
                let mut as_ = as_;
                let mut bs = bs;
                let (mut at, mut bt) = (at, bt);
                if at == Ty::Bool {
                    as_ = self.coerce(as_, Ty::Bool, Ty::Float)?;
                    at = Ty::Float;
                }
                if bt == Ty::Bool {
                    bs = self.coerce(bs, Ty::Bool, Ty::Float)?;
                    bt = Ty::Float;
                }
                if at == Ty::Int && bt != Ty::Int && bt.lanes().is_some() {
                    as_ = self.coerce(as_, Ty::Int, Ty::Float)?;
                    at = Ty::Float;
                }
                if bt == Ty::Int && at != Ty::Int && at.lanes().is_some() {
                    bs = self.coerce(bs, Ty::Int, Ty::Float)?;
                    bt = Ty::Float;
                }
                let out = match (at.lanes(), bt.lanes()) {
                    (Some(1), Some(1)) => at, // same after coercion
                    (Some(1), Some(_)) => bt,
                    (Some(_), Some(1)) => at,
                    (Some(x), Some(y)) if x == y => at,
                    // HLSL implicitly truncates the wider vector (X3206).
                    (Some(x), Some(y)) if x > y => {
                        as_ = self.coerce(as_, at, bt)?;
                        bt
                    }
                    (Some(x), Some(y)) if x < y => {
                        bs = self.coerce(bs, bt, at)?;
                        at
                    }
                    // matrix * vector / matrix * scalar.
                    _ if op == "*" => match (at, bt) {
                        (Ty::Mat2, Ty::Vec2) | (Ty::Mat3, Ty::Vec3) | (Ty::Mat4, Ty::Vec4) => bt,
                        (Ty::Vec2, Ty::Mat2) | (Ty::Vec3, Ty::Mat3) | (Ty::Vec4, Ty::Mat4) => at,
                        (Ty::Mat2 | Ty::Mat3 | Ty::Mat4, Ty::Float | Ty::Int) => {
                            bs = self.coerce(bs, bt, Ty::Float)?;
                            at
                        }
                        (Ty::Float | Ty::Int, Ty::Mat2 | Ty::Mat3 | Ty::Mat4) => {
                            as_ = self.coerce(as_, at, Ty::Float)?;
                            bt
                        }
                        _ => return Err(format!("bad operands for *: {at:?}, {bt:?}")),
                    },
                    // HLSL matrix ± scalar is component-wise; WGSL has no
                    // such operator, so splat the scalar into a matrix.
                    _ if matches!(op, "+" | "-" | "/") => {
                        let comps = |m: Ty| match m {
                            Ty::Mat2 => Some(4usize),
                            Ty::Mat3 => Some(9),
                            Ty::Mat4 => Some(16),
                            Ty::Mat2x3 => Some(6),
                            _ => None,
                        };
                        if let (Some(n), Some(1)) = (comps(at), bt.lanes()) {
                            let s = self.coerce(bs, bt, Ty::Float)?;
                            bs = format!("{}({})", wgsl_ty(at), vec![s; n].join(", "));
                            at
                        } else if let (Some(1), Some(n)) = (at.lanes(), comps(bt)) {
                            let s = self.coerce(as_, at, Ty::Float)?;
                            as_ = format!("{}({})", wgsl_ty(bt), vec![s; n].join(", "));
                            bt
                        } else {
                            return Err(format!("bad operands for {op}: {at:?}, {bt:?}"));
                        }
                    }
                    _ => return Err(format!("bad operands for {op}: {at:?}, {bt:?}")),
                };
                Ok((format!("(({as_}) {op} ({bs}))"), out))
            }
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> EResult {
        // Brace initializer lists get their type from the declaration; the
        // Decl emitter rewrites them into a typed constructor first.
        if name == "__braces" {
            return Err("brace initializer outside a declaration".into());
        }
        // Type constructors.
        if let Some(ty) = Ty::from_name(name) {
            // Matrix constructors flatten their args to scalar components in
            // argument order — HLSL allows e.g. float2x2(some_float4). The
            // argument-identical order keeps the transposed-`mul` convention
            // intact (see the module doc).
            if let Some(n) = match ty {
                Ty::Mat2 => Some(4usize),
                Ty::Mat3 => Some(9),
                Ty::Mat4 => Some(16),
                Ty::Mat2x3 => Some(6),
                _ => None,
            } {
                let mut comps = Vec::new();
                for a in args {
                    let (s, t) = self.expr(a)?;
                    match t.lanes() {
                        Some(1) => comps.push(self.coerce(s, t, Ty::Float)?),
                        Some(l) => {
                            for c in "xyzw".chars().take(l as usize) {
                                comps.push(format!("({s}).{c}"));
                            }
                        }
                        None => return Err(format!("matrix arg of type {t:?}")),
                    }
                }
                if comps.len() != n {
                    return Err(format!(
                        "{name} constructor needs {n} components, got {}",
                        comps.len()
                    ));
                }
                return Ok((format!("{}({})", wgsl_ty(ty), comps.join(", ")), ty));
            }
            if args.len() == 1 {
                let (s, t) = self.expr(&args[0])?;
                return Ok((self.coerce(s, t, ty)?, ty));
            }
            let mut parts = Vec::new();
            for a in args {
                let (s, t) = self.expr(a)?;
                // Int literal args inside a float constructor.
                let s = if t == Ty::Int {
                    self.coerce(s, Ty::Int, Ty::Float)?
                } else {
                    s
                };
                parts.push(s);
            }
            return Ok((format!("{}({})", wgsl_ty(ty), parts.join(", ")), ty));
        }
        // Texture fetches. tex2Dbias/tex2Dlod take float4 coords whose extra
        // components (bias/lod) are meaningless here (no mip chain) — drop
        // them like the include file's own fallbacks do.
        if matches!(
            name,
            "tex2D" | "tex2d" | "tex3D" | "tex3d" | "tex2Dbias" | "tex2Dlod" | "tex3Dbias"
        ) {
            let [Expr::Ident(sampler), coord] = args else {
                return Err(format!("{name} needs (sampler, coords)"));
            };
            let (tex, smp, lanes) = match sampler_helper(sampler) {
                Some((t, s, l)) => (t.to_string(), s, l),
                None => {
                    // A custom preset texture (loaded from disk by the GPU
                    // backend). Defaults to bilinear+wrap, like the original.
                    let Some(rest) = sampler.strip_prefix("sampler_") else {
                        return Err(format!("unknown sampler {sampler:?}"));
                    };
                    let lower = rest.to_ascii_lowercase();
                    let (mode, root) = sampler_mode(&lower);
                    let (root, rand_prefix) = split_rand(&root);
                    let i = self.custom_tex(&root, rand_prefix)?;
                    (format!("t_cust{i}"), mode.unwrap_or("s_fw"), 2)
                }
            };
            let (cs, ct) = self.expr(coord)?;
            let want = Ty::vec_of(lanes);
            let cs = if ct.lanes() == Some(lanes) {
                cs
            } else if ct.lanes().is_some_and(|l| l > lanes) {
                // Extra components (tex3D-on-2D fallback, bias/lod) drop.
                self.coerce(cs, ct, want)?
            } else if ct == Ty::Vec2 && lanes == 3 {
                format!("vec3f({cs}, 0.0)")
            } else {
                self.coerce(cs, ct, want)?
            };
            return Ok((
                format!("textureSampleLevel({tex}, {smp}, {cs}, 0.0)"),
                Ty::Vec4,
            ));
        }
        match name {
            "GetMain" | "GetPixel" => {
                let (cs, ct) = self.one_arg(args, name)?;
                let cs = self.coerce(cs, ct, Ty::Vec2)?;
                return Ok((format!("tex_main({cs}).xyz"), Ty::Vec3));
            }
            "GetBlur1" | "GetBlur2" | "GetBlur3" => {
                let (cs, ct) = self.one_arg(args, name)?;
                let cs = self.coerce(cs, ct, Ty::Vec2)?;
                let n = &name[7..];
                return Ok((format!("get_blur{n}({cs})"), Ty::Vec3));
            }
            "lum" => {
                let (cs, ct) = self.one_arg(args, name)?;
                // lum is a macro in the original — dot(x, float3(.32,.49,.29))
                // — so a float2 arg implicitly truncates the weight vector.
                if ct == Ty::Vec2 {
                    return Ok((format!("dot({cs}, vec2f(0.32, 0.49))"), Ty::Float));
                }
                let cs = self.coerce(cs, ct, Ty::Vec3)?;
                return Ok((format!("lum({cs})"), Ty::Float));
            }
            "mul" => {
                if args.len() != 2 {
                    return Err("mul needs 2 args".into());
                }
                let (as_, at) = self.expr(&args[0])?;
                let (bs, bt) = self.expr(&args[1])?;
                // HLSL mul(vector, vector) is the dot product.
                if at.lanes().is_some_and(|l| l > 1) && at == bt {
                    return Ok((format!("dot({as_}, {bs})"), Ty::Float));
                }
                let out = match (at, bt) {
                    (Ty::Vec2, Ty::Mat2) | (Ty::Mat2, Ty::Vec2) => Ty::Vec2,
                    (Ty::Vec3, Ty::Mat3) | (Ty::Mat3, Ty::Vec3) => Ty::Vec3,
                    (Ty::Vec4, Ty::Mat4) | (Ty::Mat4, Ty::Vec4) => Ty::Vec4,
                    // HLSL float2x3: mul(m, v3) → v2, mul(v2, m) → v3.
                    (Ty::Mat2x3, Ty::Vec3) => Ty::Vec2,
                    (Ty::Vec2, Ty::Mat2x3) => Ty::Vec3,
                    (Ty::Mat2, Ty::Mat2) => Ty::Mat2,
                    (Ty::Mat3, Ty::Mat3) => Ty::Mat3,
                    (Ty::Mat4, Ty::Mat4) => Ty::Mat4,
                    _ => return Err(format!("mul({at:?}, {bt:?}) unsupported")),
                };
                // Transposed-upload convention: mul(a, b) → (b * a).
                return Ok((format!("(({bs}) * ({as_}))"), out));
            }
            "lerp" => {
                if args.len() != 3 {
                    return Err("lerp needs 3 args".into());
                }
                let (as_, at) = self.expr(&args[0])?;
                let (bs, bt) = self.expr(&args[1])?;
                let (ts, tt) = self.expr(&args[2])?;
                let mut common = Self::common(at, bt)?;
                if common == Ty::Int {
                    common = Ty::Float;
                }
                let as_ = self.coerce(as_, at, common)?;
                let bs = self.coerce(bs, bt, common)?;
                // mix() accepts a scalar last arg for vectors.
                let ts = if tt == Ty::Int {
                    self.coerce(ts, Ty::Int, Ty::Float)?
                } else if tt.lanes() == Some(1) || tt == common {
                    ts
                } else {
                    self.coerce(ts, tt, common)?
                };
                return Ok((format!("mix({as_}, {bs}, {ts})"), common));
            }
            "frac" => return self.rename_call("fract", args),
            "rsqrt" => return self.rename_call("inverseSqrt", args),
            "ddx" => return self.rename_call("dpdx", args),
            "ddy" => return self.rename_call("dpdy", args),
            "fmod" => {
                if args.len() != 2 {
                    return Err("fmod needs 2 args".into());
                }
                return self.binary("%", &args[0], &args[1]);
            }
            "dot" | "distance" => {
                let (parts, tys) = self.promoted_args(args, 2)?;
                if tys.lanes().is_none() {
                    return Err(format!("{name} on non-vector"));
                }
                return Ok((format!("{name}({})", parts.join(", ")), Ty::Float));
            }
            "length" => {
                let (cs, ct) = self.one_arg(args, name)?;
                if ct.lanes().is_none() {
                    return Err("length on non-vector".into());
                }
                return Ok((format!("length({cs})"), Ty::Float));
            }
            "cross" => {
                let (parts, _) = self.promoted_args(args, 2)?;
                return Ok((format!("cross({})", parts.join(", ")), Ty::Vec3));
            }
            "normalize" | "reflect" | "refract" => {
                let mut parts = Vec::new();
                let mut ty = Ty::Float;
                for (i, a) in args.iter().enumerate() {
                    let (s, t) = self.expr(a)?;
                    if i == 0 {
                        ty = t;
                    }
                    parts.push(s);
                }
                // HLSL normalize(scalar) is x * rsqrt(x*x) (≈ sign); WGSL's
                // normalize only takes vectors.
                if name == "normalize" && ty.lanes() == Some(1) {
                    let s = self.coerce(parts.remove(0), ty, Ty::Float)?;
                    return Ok((format!("(({s}) * inverseSqrt(({s}) * ({s})))"), Ty::Float));
                }
                return Ok((format!("{name}({})", parts.join(", ")), ty));
            }
            _ => {}
        }
        if SAME_NAME.contains(&name) {
            let (parts, ty) = self.promoted_args(args, args.len())?;
            return Ok((format!("{name}({})", parts.join(", ")), ty));
        }
        // User-defined helper functions.
        if let Some((ptys, ret)) = self.fns.get(name).cloned() {
            if args.len() != ptys.len() {
                return Err(format!("{name} expects {} args", ptys.len()));
            }
            let mut parts = Vec::new();
            for (a, want) in args.iter().zip(&ptys) {
                let (s, t) = self.expr(a)?;
                parts.push(self.coerce(s, t, *want)?);
            }
            return Ok((format!("fn_{name}({})", parts.join(", ")), ret));
        }
        Err(format!("unknown function {name:?}"))
    }

    fn one_arg(&mut self, args: &[Expr], name: &str) -> EResult {
        let [a] = args else {
            return Err(format!("{name} needs 1 arg"));
        };
        self.expr(a)
    }

    /// A same-shape intrinsic under a different WGSL name.
    fn rename_call(&mut self, wgsl_name: &str, args: &[Expr]) -> EResult {
        let (parts, ty) = self.promoted_args(args, args.len())?;
        Ok((format!("{wgsl_name}({})", parts.join(", ")), ty))
    }

    /// Emit `n` args promoted to their common component-wise type.
    fn promoted_args(&mut self, args: &[Expr], n: usize) -> Result<(Vec<String>, Ty), String> {
        if args.len() != n {
            return Err(format!("expected {n} args, got {}", args.len()));
        }
        let mut parts = Vec::new();
        let mut common = Ty::Int;
        let mut tys = Vec::new();
        for a in args {
            let (s, t) = self.expr(a)?;
            common = Self::common(common, t)?;
            parts.push(s);
            tys.push(t);
        }
        // Intrinsics are float-typed even when every arg is an int literal.
        if common == Ty::Int {
            common = Ty::Float;
        }
        let parts = parts
            .into_iter()
            .zip(tys)
            .map(|(s, t)| self.coerce(s, t, common))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((parts, common))
    }

    // --- statements --------------------------------------------------------

    fn stmts(&mut self, body: &[Stmt], out: &mut String, indent: usize) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        for s in body {
            self.stmt(s, out, indent)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt, out: &mut String, indent: usize) -> Result<(), String> {
        let pad = "    ".repeat(indent);
        match s {
            Stmt::Decl(ty, decls) => {
                for d in decls {
                    if let Some(n) = d.arr {
                        let init = self.array_init(*ty, n, d.init.as_ref())?;
                        let wgsl = self.declare_bind(&d.name, Bind::Arr(*ty));
                        let aty = format!("array<{}, {n}>", wgsl_ty(*ty));
                        match init {
                            Some(es) => {
                                out.push_str(&format!("{pad}var {wgsl}: {aty} = {aty}({es});\n"))
                            }
                            None => out.push_str(&format!("{pad}var {wgsl}: {aty};\n")),
                        }
                        continue;
                    }
                    let init = match &d.init {
                        Some(Expr::Call(n, items)) if n == "__braces" => {
                            let mut parts = Vec::new();
                            for it in items {
                                let (es, et) = self.expr(it)?;
                                parts.push(if et == Ty::Int {
                                    self.coerce(es, Ty::Int, Ty::Float)?
                                } else {
                                    es
                                });
                            }
                            Some(format!("{}({})", wgsl_ty(*ty), parts.join(", ")))
                        }
                        Some(e) => {
                            let (es, et) = self.expr(e)?;
                            Some(self.coerce(es, et, *ty)?)
                        }
                        None => None,
                    };
                    let wgsl = self.declare(&d.name, *ty);
                    match init {
                        Some(es) => {
                            out.push_str(&format!("{pad}var {wgsl}: {} = {es};\n", wgsl_ty(*ty)));
                        }
                        None => {
                            out.push_str(&format!("{pad}var {wgsl}: {};\n", wgsl_ty(*ty)));
                        }
                    }
                }
            }
            Stmt::Assign(lhs, op, rhs) => self.assign(lhs, op, rhs, out, indent)?,
            Stmt::If(cond, then, els) => {
                let (cs, ct) = self.expr(cond)?;
                let cs = self.condition(cs, ct)?;
                out.push_str(&format!("{pad}if ({cs}) {{\n"));
                self.stmts(then, out, indent + 1)?;
                if els.is_empty() {
                    out.push_str(&format!("{pad}}}\n"));
                } else {
                    out.push_str(&format!("{pad}}} else {{\n"));
                    self.stmts(els, out, indent + 1)?;
                    out.push_str(&format!("{pad}}}\n"));
                }
            }
            Stmt::For(init, cond, inc, body) => {
                // Emit as init; loop { if !cond break; body; inc; } to keep
                // the statement machinery uniform.
                self.scopes.push(HashMap::new());
                self.stmt(init, out, indent)?;
                let (cs, ct) = self.expr(cond)?;
                let cs = self.condition(cs, ct)?;
                out.push_str(&format!("{pad}loop {{\n"));
                out.push_str(&format!("{pad}    if (!({cs})) {{ break; }}\n"));
                self.stmts(body, out, indent + 1)?;
                self.stmt(inc, out, indent + 1)?;
                out.push_str(&format!("{pad}}}\n"));
                self.scopes.pop();
            }
            Stmt::While(cond, body) => {
                let (cs, ct) = self.expr(cond)?;
                let cs = self.condition(cs, ct)?;
                out.push_str(&format!("{pad}while ({cs}) {{\n"));
                self.stmts(body, out, indent + 1)?;
                out.push_str(&format!("{pad}}}\n"));
            }
            Stmt::Return(e) => match e {
                Some(e) => {
                    let (es, _) = self.expr(e)?;
                    out.push_str(&format!("{pad}return {es};\n"));
                }
                None => out.push_str(&format!("{pad}return;\n")),
            },
            Stmt::Expr(e) => {
                let (es, _) = self.expr(e)?;
                out.push_str(&format!("{pad}_ = {es};\n"));
            }
            Stmt::Block(body) => {
                if !body.is_empty() {
                    out.push_str(&format!("{pad}{{\n"));
                    self.stmts(body, out, indent + 1)?;
                    out.push_str(&format!("{pad}}}\n"));
                }
            }
        }
        Ok(())
    }

    /// The element list of an `{a, b, …}` array initializer, coerced to the
    /// element type (`None` when there's no initializer).
    fn array_init(
        &mut self,
        ty: Ty,
        n: u32,
        init: Option<&Expr>,
    ) -> Result<Option<String>, String> {
        match init {
            Some(Expr::Call(name, items)) if name == "__braces" => {
                let lanes = ty.lanes().unwrap_or(1) as usize;
                // HLSL brace lists flatten: `float4 s[4] = { 16 scalars }`.
                if lanes > 1 && items.len() == n as usize * lanes {
                    let mut parts = Vec::new();
                    for group in items.chunks(lanes) {
                        let mut comps = Vec::new();
                        for it in group {
                            let (es, et) = self.expr(it)?;
                            comps.push(self.coerce(es, et, Ty::Float)?);
                        }
                        parts.push(format!("{}({})", wgsl_ty(ty), comps.join(", ")));
                    }
                    return Ok(Some(parts.join(", ")));
                }
                if items.len() != n as usize {
                    return Err(format!(
                        "array initializer has {} items, expected {n}",
                        items.len()
                    ));
                }
                let mut parts = Vec::new();
                for it in items {
                    let (es, et) = self.expr(it)?;
                    parts.push(self.coerce(es, et, ty)?);
                }
                Ok(Some(parts.join(", ")))
            }
            Some(_) => Err("array initializer must be a {…} list".into()),
            None => Ok(None),
        }
    }

    fn assign(
        &mut self,
        lhs: &Expr,
        op: &str,
        rhs: &Expr,
        out: &mut String,
        indent: usize,
    ) -> Result<(), String> {
        let pad = "    ".repeat(indent);
        // Expand compound ops so promotion runs through the binary path.
        let rhs_full = if op.is_empty() {
            rhs.clone()
        } else {
            let op: &'static str = match op {
                "+" => "+",
                "-" => "-",
                "*" => "*",
                _ => "/",
            };
            Expr::Binary(op, Box::new(lhs.clone()), Box::new(rhs.clone()))
        };
        // Writing to an include-file uniform: fxc treats shader constants as
        // mutable globals, so stage a local copy on first write.
        if let Some(root) = assign_root(lhs)
            && self.lookup(&root).is_none()
            && !self.materialized.contains_key(&root)
            && let Some((uexpr, uty)) = builtin_ident(&root)
        {
            if matches!(uty, Ty::Mat2 | Ty::Mat3 | Ty::Mat4) {
                return Err(format!("cannot write to matrix uniform {root}"));
            }
            let local = format!("m_{root}");
            out.push_str(&format!("{pad}var {local}: {} = {uexpr};\n", wgsl_ty(uty)));
            self.materialized.insert(root, (local, uty));
        }
        match lhs {
            Expr::Member(base, sw) if sw.len() > 1 => {
                // WGSL forbids swizzle lvalues: stage through a temp.
                let (bs, bt) = self.expr(base)?;
                if bt.lanes().is_none_or(|l| l < 2) {
                    return Err("swizzle assignment to non-vector".into());
                }
                let (rs, rt) = self.expr(&rhs_full)?;
                let want = Ty::vec_of(sw.len() as u8);
                let rs = self.coerce(rs, rt, want)?;
                let tmp = format!("_swz{}", self.tmp);
                self.tmp += 1;
                out.push_str(&format!("{pad}let {tmp} = {rs};\n"));
                for (i, c) in sw.chars().enumerate() {
                    let comp = ["x", "y", "z", "w"][i];
                    out.push_str(&format!("{pad}{bs}.{c} = {tmp}.{comp};\n"));
                }
            }
            Expr::Member(..) | Expr::Ident(_) | Expr::Index(..) => {
                let (ls, lt) = self.expr(lhs)?;
                let (rs, rt) = self.expr(&rhs_full)?;
                let rs = self.coerce(rs, rt, lt)?;
                out.push_str(&format!("{pad}{ls} = {rs};\n"));
            }
            _ => return Err("unsupported assignment target".into()),
        }
        Ok(())
    }

    /// Emit the whole shader body (plus preamble functions/globals).
    pub fn emit(&mut self, sh: &Shader) -> Result<String, String> {
        // Preamble globals become module-level `var<private>`s (functions
        // may reference them); their initializers can read per-frame
        // uniforms, so they run in a body prologue.
        let mut fns = String::new();
        let mut prologue = String::new();
        for g in &sh.globals {
            let Stmt::Decl(ty, decls) = g else { continue };
            for d in decls {
                if let Some(n) = d.arr {
                    let init = self.array_init(*ty, n, d.init.as_ref())?;
                    let wgsl = self.declare_bind(&d.name, Bind::Arr(*ty));
                    let aty = format!("array<{}, {n}>", wgsl_ty(*ty));
                    fns.push_str(&format!("var<private> {wgsl}: {aty};\n"));
                    if let Some(es) = init {
                        prologue.push_str(&format!("{wgsl} = {aty}({es});\n"));
                    }
                    continue;
                }
                let wgsl = self.declare(&d.name, *ty);
                fns.push_str(&format!("var<private> {wgsl}: {};\n", wgsl_ty(*ty)));
                if let Some(e) = &d.init {
                    let (es, et) = self.expr(e)?;
                    let es = self.coerce(es, et, *ty)?;
                    prologue.push_str(&format!("{wgsl} = {es};\n"));
                }
            }
        }
        // User functions become module-level WGSL functions — emitted into a
        // separate chunk the caller hoists outside the entry point.
        for f in &sh.fns {
            self.emit_fn(f, &mut fns)?;
        }
        let mut body = prologue;
        // The body shares one WGSL brace level with nothing else; the base
        // scope already holds the globals, so redeclarations rename.
        self.scopes.push(HashMap::new());
        for st in &sh.body {
            self.stmt(st, &mut body, 0)?;
        }
        self.scopes.pop();
        if fns.is_empty() {
            Ok(body)
        } else {
            // The wrapper splices the body inside fs_main; functions can't
            // live there, so mark them for extraction.
            Ok(format!("//__FNS__\n{fns}//__ENDFNS__\n{body}"))
        }
    }

    fn emit_fn(&mut self, f: &FnDef, out: &mut String) -> Result<(), String> {
        // Register up front so recursive/later references resolve.
        self.fns.insert(
            f.name.clone(),
            (f.params.iter().map(|(t, _)| *t).collect(), f.ret),
        );
        // WGSL parameters are immutable and share the body scope, so take
        // prefixed parameters and shadow them with mutable copies.
        let params: Vec<String> = f
            .params
            .iter()
            .map(|(t, n)| format!("p_{n}: {}", wgsl_ty(*t)))
            .collect();
        out.push_str(&format!(
            "fn fn_{}({}) -> {} {{\n",
            f.name,
            params.join(", "),
            wgsl_ty(f.ret)
        ));
        self.scopes.push(HashMap::new());
        for (t, n) in &f.params {
            out.push_str(&format!("    var {n} = p_{n};\n"));
            let _ = self.declare(n, *t);
        }
        let mut body = String::new();
        self.stmts(&f.body, &mut body, 1)?;
        self.scopes.pop();
        out.push_str(&body);
        out.push_str("}\n");
        Ok(())
    }
}
