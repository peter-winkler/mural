//! Type-aware implicit-conversion pass for converted WE shaders.
//!
//! Wallpaper Engine compiles its GLSL dialect through an HLSL-style pipeline
//! that accepts implicit conversions GLSL ES 3.00 rejects: `float x = 0`,
//! `int i = u_float`, `f * INT_MACRO`, `vec3 c = texture(...)` (truncation),
//! `vec3 v = someFloat` (broadcast), `if (someFloat)`, `someFloat.x`, `a % b`
//! on floats. This pass walks the parsed shader with a scoped symbol table,
//! infers expression types where it can, and makes those conversions explicit.
//!
//! It only acts when both sides' types are known; anything it cannot type
//! (macros, preamble helpers, structs) is left untouched, so a shader that
//! already compiles is not changed in meaning.

use std::collections::HashMap;

use glsl::syntax::{
    AssignmentOp, BinaryOp, Condition, Declaration, Expr, ExternalDeclaration, ForInitStatement,
    FunIdentifier, FunctionParameterDeclaration, Identifier, InitDeclaratorList, Initializer,
    IterationStatement, JumpStatement, Preprocessor, PreprocessorDefine, SelectionRestStatement,
    SimpleStatement, Statement, StorageQualifier, TranslationUnit, TypeQualifierSpec,
    TypeSpecifierNonArray, UnaryOp,
};

/// A GLSL value type, as far as this pass needs to know it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ty {
    Float(u8),
    Int(u8),
    UInt(u8),
    Bool(u8),
    Mat(u8),
    Unknown,
}

impl Ty {
    fn dim(self) -> u8 {
        match self {
            Ty::Float(n) | Ty::Int(n) | Ty::UInt(n) | Ty::Bool(n) | Ty::Mat(n) => n,
            Ty::Unknown => 0,
        }
    }
    fn is_float(self) -> bool {
        matches!(self, Ty::Float(_))
    }
    fn is_intlike(self) -> bool {
        matches!(self, Ty::Int(_) | Ty::UInt(_))
    }
    fn known(self) -> bool {
        self != Ty::Unknown
    }
}

fn ty_of_spec(t: &TypeSpecifierNonArray) -> Ty {
    use TypeSpecifierNonArray as T;
    match t {
        T::Float => Ty::Float(1),
        T::Vec2 => Ty::Float(2),
        T::Vec3 => Ty::Float(3),
        T::Vec4 => Ty::Float(4),
        T::Int => Ty::Int(1),
        T::IVec2 => Ty::Int(2),
        T::IVec3 => Ty::Int(3),
        T::IVec4 => Ty::Int(4),
        T::UInt => Ty::UInt(1),
        T::UVec2 => Ty::UInt(2),
        T::UVec3 => Ty::UInt(3),
        T::UVec4 => Ty::UInt(4),
        T::Bool => Ty::Bool(1),
        T::BVec2 => Ty::Bool(2),
        T::BVec3 => Ty::Bool(3),
        T::BVec4 => Ty::Bool(4),
        T::Mat2 => Ty::Mat(2),
        T::Mat3 => Ty::Mat(3),
        T::Mat4 => Ty::Mat(4),
        _ => Ty::Unknown,
    }
}

fn ty_of_name(name: &str) -> Ty {
    match name {
        "float" => Ty::Float(1),
        "vec2" => Ty::Float(2),
        "vec3" => Ty::Float(3),
        "vec4" => Ty::Float(4),
        "int" => Ty::Int(1),
        "ivec2" => Ty::Int(2),
        "ivec3" => Ty::Int(3),
        "ivec4" => Ty::Int(4),
        "uint" => Ty::UInt(1),
        "bool" => Ty::Bool(1),
        "mat2" => Ty::Mat(2),
        "mat3" => Ty::Mat(3),
        "mat4" => Ty::Mat(4),
        _ => Ty::Unknown,
    }
}

fn float_ctor(n: u8) -> &'static str {
    ["float", "float", "vec2", "vec3", "vec4"][n as usize]
}

/// HLSL (fxc) zeroes uninitialised locals; GLSL leaves them undefined, so
/// `float d; d += x;` came out NaN and 3011126896's atmosphere painted the
/// scene black. Give unqualified scalar/vector float and int locals a zero.
fn zero_init_locals(d: &mut Declaration) {
    let Declaration::InitDeclaratorList(InitDeclaratorList { head, tail }) = d else {
        return;
    };
    if head.ty.qualifier.is_some() || head.ty.ty.array_specifier.is_some() {
        return;
    }
    let zero = match ty_of_spec(&head.ty.ty.ty) {
        Ty::Float(1) => Expr::FloatConst(0.0),
        Ty::Float(n) => call(float_ctor(n), vec![Expr::FloatConst(0.0)]),
        Ty::Int(1) => Expr::IntConst(0),
        _ => return,
    };
    if head.name.is_some() && head.initializer.is_none() && head.array_specifier.is_none() {
        head.initializer = Some(Initializer::Simple(Box::new(zero.clone())));
    }
    for t in tail.iter_mut() {
        if t.initializer.is_none() && t.ident.array_spec.is_none() {
            t.initializer = Some(Initializer::Simple(Box::new(zero.clone())));
        }
    }
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::FunCall(FunIdentifier::Identifier(Identifier(name.into())), args)
}

/// Built-ins that return the type of their first argument (genType).
const GEN_FIRST: &[&str] = &[
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "exp",
    "log",
    "exp2",
    "log2",
    "sqrt",
    "inversesqrt",
    "abs",
    "sign",
    "floor",
    "ceil",
    "fract",
    "frac", // HLSL spelling, a preamble macro for fract
    "round",
    "trunc",
    "mod",
    "min",
    "max",
    "clamp",
    "normalize",
    "reflect",
    "refract",
    "radians",
    "degrees",
    "fwidth",
    "dFdx",
    "dFdy",
    "saturate",
    "log10",
    "roundEven",
];
/// Built-ins that only take floating-point arguments.
const FLOAT_ONLY: &[&str] = &[
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "exp",
    "log",
    "exp2",
    "log2",
    "sqrt",
    "inversesqrt",
    "floor",
    "ceil",
    "fract",
    "round",
    "trunc",
    "mod",
    "normalize",
    "pow",
    "mix",
    "step",
    "smoothstep",
    "length",
    "distance",
    "dot",
    "radians",
    "degrees",
    "saturate",
    "log10",
    "lerp",
    "frac",
];

#[derive(Default)]
struct Scopes {
    stack: Vec<HashMap<String, (Ty, bool)>>, // (type, is_array)
    functions: HashMap<String, (Ty, Vec<Ty>)>,
}

impl Scopes {
    fn get(&self, n: &str) -> Option<(Ty, bool)> {
        self.stack.iter().rev().find_map(|s| s.get(n).copied())
    }
    fn set(&mut self, n: &str, t: Ty, arr: bool) {
        if let Some(top) = self.stack.last_mut() {
            top.insert(n.to_string(), (t, arr));
        }
    }
}

pub(super) struct TypeFixer {
    s: Scopes,
    ret: Ty,
    in_fn: bool,
    consts: std::collections::HashSet<String>,
    pub(super) changes: usize,
}

impl TypeFixer {
    fn new() -> Self {
        let mut s = Scopes::default();
        let mut g = HashMap::new();
        // Harness-provided globals (see the preamble).
        for (n, t) in [
            ("vUv", Ty::Float(2)),
            ("iTime", Ty::Float(1)),
            ("iResolution", Ty::Float(2)),
            ("iMouse", Ty::Float(2)),
            ("fragColor", Ty::Float(4)),
            ("gl_FragColor", Ty::Float(4)),
            ("gl_FragCoord", Ty::Float(4)),
        ] {
            g.insert(n.to_string(), (t, false));
        }
        s.stack.push(g);
        TypeFixer {
            s,
            ret: Ty::Unknown,
            in_fn: false,
            consts: Default::default(),
            changes: 0,
        }
    }

    // ── type inference ──────────────────────────────────────────────────────

    fn infer(&self, e: &Expr) -> Ty {
        match e {
            Expr::IntConst(_) => Ty::Int(1),
            Expr::UIntConst(_) => Ty::UInt(1),
            Expr::FloatConst(_) | Expr::DoubleConst(_) => Ty::Float(1),
            Expr::BoolConst(_) => Ty::Bool(1),
            Expr::Variable(id) => self.s.get(&id.0).map(|(t, _)| t).unwrap_or(Ty::Unknown),
            Expr::Unary(UnaryOp::Not, _) => Ty::Bool(1),
            Expr::Unary(_, x) => self.infer(x),
            Expr::Binary(op, a, b) => self.infer_binary(op, a, b),
            Expr::Ternary(_, a, b) => {
                let (ta, tb) = (self.infer(a), self.infer(b));
                if ta == tb {
                    ta
                } else {
                    Ty::Unknown
                }
            }
            Expr::Assignment(l, _, _) => self.infer(l),
            Expr::Bracket(base, spec) => {
                // `a[i][j]` is one Bracket with two dimensions.
                let mut dims = spec.dimensions.0.len();
                let mut t = self.infer(base);
                if let Expr::Variable(id) = base.as_ref() {
                    if let Some((et, true)) = self.s.get(&id.0) {
                        t = et; // first index selects the array element
                        dims -= 1;
                    }
                }
                for _ in 0..dims {
                    t = match t {
                        Ty::Float(n) if n > 1 => Ty::Float(1),
                        Ty::Int(n) if n > 1 => Ty::Int(1),
                        Ty::Mat(n) => Ty::Float(n),
                        _ => Ty::Unknown,
                    };
                }
                t
            }
            Expr::FunCall(FunIdentifier::Identifier(id), args) => self.infer_call(&id.0, args),
            Expr::FunCall(..) => Ty::Unknown,
            Expr::Dot(base, field) => {
                let f = &field.0;
                if f.is_empty() || f.len() > 4 || !f.chars().all(|c| "xyzwrgbastpq".contains(c)) {
                    return Ty::Unknown;
                }
                let n = f.len() as u8;
                match self.infer(base) {
                    Ty::Float(_) => Ty::Float(n),
                    Ty::Int(_) => Ty::Int(n),
                    Ty::UInt(_) => Ty::UInt(n),
                    Ty::Bool(_) => Ty::Bool(n),
                    _ => Ty::Unknown,
                }
            }
            Expr::PostInc(x) | Expr::PostDec(x) => self.infer(x),
            Expr::Comma(_, b) => self.infer(b),
        }
    }

    fn infer_binary(&self, op: &BinaryOp, a: &Expr, b: &Expr) -> Ty {
        use BinaryOp::*;
        match op {
            Or | Xor | And | Equal | NonEqual | LT | GT | LTE | GTE => Ty::Bool(1),
            _ => {
                let (ta, tb) = (self.infer(a), self.infer(b));
                if !ta.known() || !tb.known() {
                    return Ty::Unknown;
                }
                match (ta, tb) {
                    (Ty::Mat(n), Ty::Float(m)) | (Ty::Float(m), Ty::Mat(n)) if m == n => {
                        Ty::Float(n)
                    }
                    (Ty::Mat(n), Ty::Float(1)) | (Ty::Float(1), Ty::Mat(n)) => Ty::Mat(n),
                    (Ty::Mat(n), Ty::Mat(_)) => Ty::Mat(n),
                    // HLSL truncates the longer vector: vec2 * vec4 is a vec2.
                    (Ty::Float(n), Ty::Float(m)) if n > 1 && m > 1 && n != m => {
                        Ty::Float(n.min(m))
                    }
                    _ => {
                        let n = ta.dim().max(tb.dim());
                        if ta.is_float() || tb.is_float() {
                            Ty::Float(n)
                        } else if matches!(ta, Ty::UInt(_)) || matches!(tb, Ty::UInt(_)) {
                            Ty::UInt(n)
                        } else {
                            Ty::Int(n)
                        }
                    }
                }
            }
        }
    }

    fn infer_call(&self, name: &str, args: &[Expr]) -> Ty {
        let ctor = ty_of_name(name);
        if ctor.known() {
            return ctor;
        }
        let arg = |i: usize| args.get(i).map(|a| self.infer(a)).unwrap_or(Ty::Unknown);
        match name {
            "texture" | "texture2D" | "textureLod" | "texture2DLod" | "textureGrad"
            | "texSample2D" | "texSample2DLod" | "texelFetch" | "textureCube" => Ty::Float(4),
            "length" | "distance" | "dot" | "determinant" => Ty::Float(1),
            "cross" => Ty::Float(3),
            "step" => arg(1).to_float(),
            "smoothstep" => arg(2).to_float(),
            // HLSL lerp of scalars by a vector weight is a vector (2743105226:
            // `mix(g_Strength.x, g_Strength.y, texture2D(...))`).
            "mix" | "lerp" if arg(0).dim() == 1 && arg(1).dim() == 1 && arg(2).dim() > 1 => {
                arg(2).to_float()
            }
            "pow" | "mix" | "lerp" => {
                let (a, b) = (arg(0), arg(1));
                if a.dim() == b.dim() || b.dim() == 1 {
                    a.to_float()
                } else {
                    Ty::Unknown
                }
            }
            n if GEN_FIRST.contains(&n) => {
                let a = arg(0);
                if FLOAT_ONLY.contains(&n) {
                    a.to_float()
                } else {
                    a
                }
            }
            n => self
                .s
                .functions
                .get(n)
                .map(|(r, _)| *r)
                .unwrap_or(Ty::Unknown),
        }
    }

    // ── conversions ─────────────────────────────────────────────────────────

    /// Rewrite `e` (of type `have`) so it has type `want`, where GLSL ES needs
    /// an explicit conversion and the intent is unambiguous.
    fn coerce(&mut self, e: &mut Expr, want: Ty, have: Ty) {
        if !want.known() || !have.known() || want == have {
            return;
        }
        let taken = std::mem::replace(e, Expr::IntConst(0));
        let new = match (want, have) {
            // int → float of the same shape
            (Ty::Float(n), Ty::Int(m) | Ty::UInt(m)) if n == m => to_float_expr(taken, n),
            // scalar → vector broadcast
            (Ty::Float(n), Ty::Float(1)) if n > 1 => call(float_ctor(n), vec![taken]),
            (Ty::Float(n), Ty::Int(1) | Ty::UInt(1)) if n > 1 => {
                call(float_ctor(n), vec![to_float_expr(taken, 1)])
            }
            // vector truncation (HLSL implicit)
            (Ty::Float(n), Ty::Float(m)) if m > n => {
                Expr::Dot(Box::new(taken), Identifier("xyzw"[..n as usize].into()))
            }
            // vector widening: WE's vec4 `v_TexCoord` is Mural's vec2 `vUv`, so
            // `get_noise(v_TexCoord)` arrives as a vec2 for a vec4 parameter
            // (2447343693). Pad with zeros; GLSL would refuse it otherwise.
            (Ty::Float(n), Ty::Float(m)) if m > 1 && m < n => {
                let mut args = vec![taken];
                args.extend((m..n).map(|_| Expr::FloatConst(0.0)));
                call(float_ctor(n), args)
            }
            // float → int
            // bool → float (HLSL implicit: `f *= someBool`)
            (Ty::Float(n), Ty::Bool(m)) if n == m => call(float_ctor(n), vec![taken]),
            (Ty::Float(n), Ty::Bool(1)) if n > 1 => {
                call(float_ctor(n), vec![call("float", vec![taken])])
            }
            // bool → int (`barLeft *= isLeftChannel`, 3444535389)
            (Ty::Int(1), Ty::Bool(1)) => call("int", vec![taken]),
            (Ty::Int(1), Ty::Float(1)) => call("int", vec![taken]),
            (Ty::UInt(1), Ty::Float(1)) => call("uint", vec![taken]),
            (Ty::Int(1), Ty::UInt(1)) => call("int", vec![taken]),
            (Ty::UInt(1), Ty::Int(1)) => match taken {
                Expr::IntConst(v) if v >= 0 => Expr::UIntConst(v as u32),
                t => call("uint", vec![t]),
            },
            (_, _) => {
                *e = taken;
                return;
            }
        };
        *e = new;
        self.changes += 1;
    }

    /// Make a condition boolean (`if (f)` → `if (f != 0.0)`).
    fn boolify(&mut self, e: &mut Expr) {
        let zero = match self.infer(e) {
            Ty::Float(1) => Expr::FloatConst(0.0),
            Ty::Int(1) => Expr::IntConst(0),
            _ => return,
        };
        let taken = std::mem::replace(e, Expr::BoolConst(false));
        *e = Expr::Binary(BinaryOp::NonEqual, Box::new(taken), Box::new(zero));
        self.changes += 1;
    }

    fn fix_expr(&mut self, e: &mut Expr) {
        // Children first, so inference sees fixed sub-expressions.
        match e {
            Expr::Unary(_, x) | Expr::PostInc(x) | Expr::PostDec(x) | Expr::Dot(x, _) => {
                self.fix_expr(x)
            }
            Expr::Binary(_, a, b) | Expr::Comma(a, b) | Expr::Assignment(a, _, b) => {
                self.fix_expr(a);
                self.fix_expr(b);
            }
            Expr::Ternary(c, a, b) => {
                self.fix_expr(c);
                self.fix_expr(a);
                self.fix_expr(b);
                self.boolify(c);
            }
            Expr::Bracket(a, _) => self.fix_expr(a),
            Expr::FunCall(_, args) => args.iter_mut().for_each(|a| self.fix_expr(a)),
            _ => {}
        }

        match e {
            // scalar swizzle: `f.x` → `f`, `f.xx` → `vec2(f)`
            Expr::Dot(base, field)
                if self.infer(base) == Ty::Float(1)
                    && !field.0.is_empty()
                    && field.0.chars().all(|c| c == 'x' || c == 'r') =>
            {
                let n = field.0.len() as u8;
                let b = std::mem::replace(base.as_mut(), Expr::IntConst(0));
                *e = if n == 1 {
                    b
                } else {
                    call(float_ctor(n), vec![b])
                };
                self.changes += 1;
            }
            Expr::Binary(op, a, b) => {
                use BinaryOp::*;
                let (ta, tb) = (self.infer(a), self.infer(b));
                let arith = matches!(
                    op,
                    Add | Sub | Mult | Div | LT | GT | LTE | GTE | Equal | NonEqual
                );
                let uint_int = |x: Ty, y: Ty| {
                    matches!(x, Ty::UInt(1)) && matches!(y, Ty::Int(1))
                };
                if (arith || matches!(op, Mod)) && uint_int(ta, tb) {
                    // GLSL ES has no implicit int → uint: `u + 1` → `u + 1u`.
                    self.coerce(b, ta, tb);
                } else if (arith || matches!(op, Mod)) && uint_int(tb, ta) {
                    self.coerce(a, tb, ta);
                } else if arith && ta.is_float() && tb.is_intlike() {
                    self.coerce(b, Ty::Float(tb.dim()), tb);
                } else if arith && tb.is_float() && ta.is_intlike() {
                    self.coerce(a, Ty::Float(ta.dim()), ta);
                } else if matches!(op, Add | Sub | Mult | Div)
                    && ta.is_float()
                    && matches!(tb, Ty::Bool(_))
                {
                    // HLSL arithmetic on a comparison: `(depth < limit) * 6.0`
                    // (2798319181's bokeh blur).
                    self.coerce(b, Ty::Float(tb.dim()), tb);
                } else if matches!(op, Add | Sub | Mult | Div)
                    && tb.is_float()
                    && matches!(ta, Ty::Bool(_))
                {
                    self.coerce(a, Ty::Float(ta.dim()), ta);
                } else if matches!(op, Add | Sub | Mult | Div)
                    && matches!((ta, tb), (Ty::Float(n), Ty::Float(m)) if n > 1 && m > 1 && n != m)
                {
                    // HLSL truncates the longer vector (3000562427's pixelate:
                    // `round(v_PixelCoord) * v_PixelSize`, a vec2 and a vec4).
                    let k = Ty::Float(ta.dim().min(tb.dim()));
                    if ta.dim() > tb.dim() {
                        self.coerce(a, k, ta);
                    } else {
                        self.coerce(b, k, tb);
                    }
                } else if matches!(op, Mod) && (ta.is_float() || tb.is_float()) {
                    // `%` is integer-only in GLSL ES; WE allows it on floats.
                    let (mut a2, mut b2) = (
                        std::mem::replace(a.as_mut(), Expr::IntConst(0)),
                        std::mem::replace(b.as_mut(), Expr::IntConst(0)),
                    );
                    if ta.is_intlike() {
                        self.coerce(&mut a2, Ty::Float(ta.dim()), ta);
                    }
                    if tb.is_intlike() {
                        self.coerce(&mut b2, Ty::Float(tb.dim()), tb);
                    }
                    *e = call("mod", vec![a2, b2]);
                    self.changes += 1;
                } else if matches!(op, And | Or | Xor) {
                    self.boolify(a);
                    self.boolify(b);
                }
            }
            Expr::Assignment(l, op, r) => {
                let (tl, tr) = (self.infer(l), self.infer(r));
                match op {
                    AssignmentOp::Equal => self.coerce(r, tl, tr),
                    AssignmentOp::Add
                    | AssignmentOp::Sub
                    | AssignmentOp::Mult
                    | AssignmentOp::Div => {
                        if tl.is_float() && (tr.is_intlike() || matches!(tr, Ty::Bool(_))) {
                            self.coerce(r, Ty::Float(tr.dim()), tr);
                        } else if (tl.is_intlike() && matches!(tr, Ty::Bool(1)))
                            || (tl.is_float() && tr.is_float() && tr.dim() > tl.dim())
                        {
                            // `i *= b` → `i *= int(b)`; `f += v.xy` → `f += v.x`
                            self.coerce(r, tl, tr);
                        } else if tl.is_intlike() && tr.is_float() && tl.dim() == 1 {
                            // `i += f` → `i += int(f)`
                            self.coerce(r, tl, tr);
                        }
                    }
                    _ => {}
                }
            }
            Expr::FunCall(FunIdentifier::Identifier(id), args) => {
                let name = id.0.clone();
                if FLOAT_ONLY.contains(&name.as_str())
                    || (matches!(name.as_str(), "min" | "max" | "clamp" | "abs")
                        && args.iter().any(|a| self.infer(a).is_float()))
                {
                    for a in args.iter_mut() {
                        let t = self.infer(a);
                        if t.is_intlike() {
                            self.coerce(a, Ty::Float(t.dim()), t);
                        }
                    }
                }
                if matches!(
                    name.as_str(),
                    "texture"
                        | "texture2D"
                        | "texSample2D"
                        | "textureLod"
                        | "texture2DLod"
                        | "texSample2DLod"
                ) {
                    if let Some(uv) = args.get_mut(1) {
                        let t = self.infer(uv);
                        if t.is_float() && t.dim() > 2 {
                            self.coerce(uv, Ty::Float(2), t);
                        }
                    }
                }
                if matches!(name.as_str(), "mix" | "lerp") && args.len() == 3 {
                    // HLSL lerp(vec2, vec2, vec4) truncates the weight
                    // (2743105226's waterflow: `mix(g_Scale, g_Scale, texture2D(..))`).
                    let (ta, tb, tt) = (self.infer(&args[0]), self.infer(&args[1]), self.infer(&args[2]));
                    if ta.is_float() && ta == tb && ta.dim() > 1 && tt.is_float() && tt.dim() > ta.dim() {
                        self.coerce(&mut args[2], ta, tt);
                    }
                }
                if let Some((_, params)) = self.s.functions.get(&name).cloned() {
                    if params.len() == args.len() {
                        for (a, p) in args.iter_mut().zip(params) {
                            let t = self.infer(a);
                            self.coerce(a, p, t);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// A GLSL ES constant expression (literals, constructors of constants,
    /// const variables and numeric `#define`s).
    fn is_const_expr(&self, e: &Expr) -> bool {
        match e {
            Expr::IntConst(_)
            | Expr::UIntConst(_)
            | Expr::FloatConst(_)
            | Expr::DoubleConst(_)
            | Expr::BoolConst(_) => true,
            Expr::Variable(id) => self.consts.contains(&id.0),
            Expr::Unary(_, x) | Expr::Dot(x, _) => self.is_const_expr(x),
            Expr::Binary(_, a, b) => self.is_const_expr(a) && self.is_const_expr(b),
            Expr::Ternary(c, a, b) => {
                self.is_const_expr(c) && self.is_const_expr(a) && self.is_const_expr(b)
            }
            Expr::FunCall(FunIdentifier::Identifier(id), args) => {
                ty_of_name(&id.0).known() && args.iter().all(|a| self.is_const_expr(a))
            }
            _ => false,
        }
    }

    fn fix_decl(&mut self, d: &mut Declaration) {
        match d {
            Declaration::InitDeclaratorList(InitDeclaratorList { head, tail }) => {
                let ty = ty_of_spec(&head.ty.ty.ty);
                let is_const = head.ty.qualifier.as_ref().is_some_and(|q| {
                    q.qualifiers
                        .0
                        .iter()
                        .any(|x| matches!(x, TypeQualifierSpec::Storage(StorageQualifier::Const)))
                });
                if is_const {
                    let all_const = std::iter::once(head.initializer.as_ref())
                        .chain(tail.iter().map(|t| t.initializer.as_ref()))
                        .all(|i| match i {
                            Some(Initializer::Simple(e)) => self.is_const_expr(e),
                            _ => true,
                        });
                    if all_const {
                        if let Some(n) = &head.name {
                            self.consts.insert(n.0.clone());
                        }
                        for t in tail.iter() {
                            self.consts.insert(t.ident.ident.0.clone());
                        }
                    } else if self.in_fn {
                        // WE (HLSL) `const` means read-only; GLSL ES needs a
                        // constant initializer, so drop the qualifier locally.
                        if let Some(q) = head.ty.qualifier.as_mut() {
                            q.qualifiers.0.retain(|x| {
                                !matches!(x, TypeQualifierSpec::Storage(StorageQualifier::Const))
                            });
                            if q.qualifiers.0.is_empty() {
                                head.ty.qualifier = None;
                            }
                        }
                        self.changes += 1;
                    }
                }
                let head_arr = head.ty.ty.array_specifier.is_some();
                if let Some(Initializer::Simple(e)) = head.initializer.as_mut() {
                    self.fix_expr(e);
                    if !head_arr && head.array_specifier.is_none() {
                        let t = self.infer(e);
                        self.coerce(e, ty, t);
                    }
                }
                if let Some(n) = &head.name {
                    self.s
                        .set(&n.0, ty, head_arr || head.array_specifier.is_some());
                }
                for t in tail.iter_mut() {
                    let arr = head_arr || t.ident.array_spec.is_some();
                    if let Some(Initializer::Simple(e)) = t.initializer.as_mut() {
                        self.fix_expr(e);
                        if !arr {
                            let have = self.infer(e);
                            self.coerce(e, ty, have);
                        }
                    }
                    self.s.set(&t.ident.ident.0, ty, arr);
                }
            }
            _ => {}
        }
    }

    fn fix_stmt(&mut self, st: &mut Statement) {
        match st {
            Statement::Compound(c) => {
                self.s.stack.push(HashMap::new());
                for s in c.statement_list.iter_mut() {
                    self.fix_stmt(s);
                }
                self.s.stack.pop();
            }
            Statement::Simple(s) => match s.as_mut() {
                SimpleStatement::Declaration(d) => {
                    zero_init_locals(d);
                    self.fix_decl(d)
                }
                SimpleStatement::Expression(Some(e)) => self.fix_expr(e),
                SimpleStatement::Selection(sel) => {
                    self.fix_expr(&mut sel.cond);
                    self.boolify(&mut sel.cond);
                    match &mut sel.rest {
                        SelectionRestStatement::Statement(a) => self.fix_stmt(a),
                        SelectionRestStatement::Else(a, b) => {
                            self.fix_stmt(a);
                            self.fix_stmt(b);
                        }
                    }
                }
                SimpleStatement::Iteration(it) => {
                    self.s.stack.push(HashMap::new());
                    match it {
                        IterationStatement::While(c, body) => {
                            if let Condition::Expr(e) = c {
                                self.fix_expr(e);
                                self.boolify(e);
                            }
                            self.fix_stmt(body);
                        }
                        IterationStatement::DoWhile(body, e) => {
                            self.fix_stmt(body);
                            self.fix_expr(e);
                            self.boolify(e);
                        }
                        IterationStatement::For(init, rest, body) => {
                            match init {
                                ForInitStatement::Declaration(d) => self.fix_decl(d),
                                ForInitStatement::Expression(Some(e)) => self.fix_expr(e),
                                _ => {}
                            }
                            if let Some(Condition::Expr(e)) = rest.condition.as_mut() {
                                self.fix_expr(e);
                                self.boolify(e);
                            }
                            if let Some(p) = rest.post_expr.as_mut() {
                                self.fix_expr(p);
                            }
                            self.fix_stmt(body);
                        }
                    }
                    self.s.stack.pop();
                }
                SimpleStatement::Jump(JumpStatement::Return(Some(e))) => {
                    self.fix_expr(e);
                    let (want, have) = (self.ret, self.infer(e));
                    self.coerce(e, want, have);
                }
                SimpleStatement::Switch(sw) => {
                    self.fix_expr(&mut sw.head);
                    for s in sw.body.iter_mut() {
                        self.fix_stmt(s);
                    }
                }
                _ => {}
            },
        }
    }

    pub(super) fn run(tu: &mut TranslationUnit) -> usize {
        Self::run_with_globals(tu, &[])
    }

    /// Like [`run`](Self::run), with extra globals declared outside the
    /// translation unit (harness-declared property uniforms): `(name, glsl type)`.
    pub(super) fn run_with_globals(tu: &mut TranslationUnit, extra: &[(String, String)]) -> usize {
        let mut f = TypeFixer::new();
        for (name, ty) in extra {
            let t = match ty.as_str() {
                "float" => Ty::Float(1),
                "vec2" => Ty::Float(2),
                "vec3" => Ty::Float(3),
                "vec4" => Ty::Float(4),
                "int" => Ty::Int(1),
                "ivec2" => Ty::Int(2),
                "ivec3" => Ty::Int(3),
                "ivec4" => Ty::Int(4),
                "bool" => Ty::Bool(1),
                "mat2" => Ty::Mat(2),
                "mat3" => Ty::Mat(3),
                "mat4" => Ty::Mat(4),
                _ => continue,
            };
            f.s.stack[0].insert(name.clone(), (t, false));
        }
        // Pass 1: function signatures and `#define NAME <number>` constants.
        for ed in tu.0 .0.iter() {
            match ed {
                ExternalDeclaration::FunctionDefinition(fd) => {
                    let ret = ty_of_spec(&fd.prototype.ty.ty.ty);
                    let params = fd
                        .prototype
                        .parameters
                        .iter()
                        .map(|p| match p {
                            FunctionParameterDeclaration::Named(_, d)
                                if d.ty.array_specifier.is_none()
                                    && d.ident.array_spec.is_none() =>
                            {
                                ty_of_spec(&d.ty.ty)
                            }
                            _ => Ty::Unknown,
                        })
                        .collect();
                    // Overloaded user functions: do not guess between them.
                    if f.s.functions.contains_key(&fd.prototype.name.0) {
                        f.s.functions
                            .insert(fd.prototype.name.0.clone(), (Ty::Unknown, vec![]));
                    } else {
                        f.s.functions
                            .insert(fd.prototype.name.0.clone(), (ret, params));
                    }
                }
                ExternalDeclaration::Preprocessor(Preprocessor::Define(
                    PreprocessorDefine::ObjectLike { ident, value },
                )) => {
                    let v = value.trim();
                    let t = if v.parse::<i32>().is_ok() {
                        Ty::Int(1)
                    } else if v.parse::<f32>().is_ok()
                        || v.trim_end_matches('f').parse::<f32>().is_ok()
                    {
                        Ty::Float(1)
                    } else {
                        Ty::Unknown
                    };
                    if t.known() {
                        f.s.set(&ident.0, t, false);
                        f.consts.insert(ident.0.clone());
                    }
                }
                _ => {}
            }
        }
        // Pass 2: globals and function bodies, in order.
        for ed in tu.0 .0.iter_mut() {
            match ed {
                ExternalDeclaration::Declaration(d) => f.fix_decl(d),
                ExternalDeclaration::FunctionDefinition(fd) => {
                    f.ret = ty_of_spec(&fd.prototype.ty.ty.ty);
                    f.in_fn = true;
                    f.s.stack.push(HashMap::new());
                    for p in &fd.prototype.parameters {
                        if let FunctionParameterDeclaration::Named(_, d) = p {
                            let arr =
                                d.ty.array_specifier.is_some() || d.ident.array_spec.is_some();
                            f.s.set(&d.ident.ident.0, ty_of_spec(&d.ty.ty), arr);
                        }
                    }
                    for s in fd.statement.statement_list.iter_mut() {
                        f.fix_stmt(s);
                    }
                    f.s.stack.pop();
                    f.in_fn = false;
                }
                _ => {}
            }
        }
        f.changes
    }
}

impl Ty {
    fn to_float(self) -> Ty {
        match self {
            Ty::Int(n) | Ty::UInt(n) | Ty::Float(n) => Ty::Float(n),
            t => t,
        }
    }
}

fn to_float_expr(e: Expr, n: u8) -> Expr {
    match e {
        Expr::IntConst(v) if n == 1 => Expr::FloatConst(v as f32),
        Expr::UIntConst(v) if n == 1 => Expr::FloatConst(v as f32),
        Expr::Unary(UnaryOp::Minus, inner) if n == 1 && matches!(*inner, Expr::IntConst(_)) => {
            if let Expr::IntConst(v) = *inner {
                Expr::FloatConst(-(v as f32))
            } else {
                unreachable!()
            }
        }
        other => call(float_ctor(n), vec![other]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glsl::parser::Parse;

    fn fix(src: &str) -> String {
        let mut tu = TranslationUnit::parse(src).expect("parse");
        TypeFixer::run(&mut tu);
        let mut out = String::new();
        glsl::transpiler::glsl::show_translation_unit(&mut out, &tu);
        out.split_whitespace().collect::<String>()
    }

    /// Whitespace-insensitive contains.
    fn has(o: &str, needle: &str) -> bool {
        o.contains(&needle.split_whitespace().collect::<String>())
    }

    #[test]
    fn hlsl_vector_width_mismatches_truncate() {
        let o = fix("void main() { vec2 p = vec2(1.0); vec4 s = vec4(2.0); vec2 t = p * s; float a = 0.0; float b = 1.0; vec4 w = vec4(0.5); float k = mix(a, b, w); }");
        assert!(o.contains("vec2t=p*s.xy;"), "{o}");
        assert!(o.contains("floatk=mix(a,b,w).x;"), "{o}");
        let o = fix("void main() { vec2 s = vec2(1.0); vec4 w = vec4(0.5); vec2 r = mix(s, s, w); }");
        assert!(o.contains("vec2r=mix(s,s,w.xy);"), "{o}");
    }

    #[test]
    fn uninitialised_locals_are_zeroed() {
        let o = fix("float g; void main() { float a, b = 1.0; vec3 c; int i; a += b; }");
        assert!(o.contains("floata=0.,b=1.;") || o.contains("floata=0.0,b=1.0;"), "{o}");
        assert!(o.contains("vec3c=vec3(0.") , "{o}");
        assert!(o.contains("inti=0;"), "{o}");
        assert!(o.contains("floatg;"), "{o}");
    }

    #[test]
    fn hlsl_frac_broadcasts_and_short_vectors_widen() {
        // 2447343693 contrast_based_sharpness: `float2 n = frac(scalar);` and a
        // vec4 parameter fed Mural's vec2 texcoord.
        let o = fix("vec3 g(vec4 c) { return c.xyz; } void main() { float s = 0.5; vec2 n = frac(s * 2.0); vec2 uv = vec2(0.1); vec3 r = g(uv); }");
        assert!(has(&o, "vec2 n = vec2(frac(s * 2.))") || has(&o, "vec2 n = vec2(frac(s*2.0))") || o.contains("vec2n=vec2(frac("), "{o}");
        assert!(o.contains("g(vec4(uv,0.,0.))") || o.contains("g(vec4(uv,0.0,0.0))"), "{o}");
    }

    #[test]
    fn uint_plus_int_literal_gets_uint_suffix() {
        // 2801953171 audio bars: `uint b = (a+1)%64;` (HLSL implicit int→uint).
        let o = fix("void main() { uint a = 3u; uint b = (a + 1) % 64; int c = 2; uint d = a * c; }");
        assert!(has(&o, "a + 1u"), "{o}");
        assert!(has(&o, "% 64u"), "{o}");
        assert!(has(&o, "a * uint(c)"), "{o}");
    }

    #[test]
    fn lerp_int_args_and_bool_multiply() {
        // 2801953171 audio bars: `lerp(0, 1, x)` and `f *= someBool`.
        let o = fix("uniform float u; void main() { float v = lerp(0, 1, u); bool b = u < 0.5; float f = 1.0; f *= b; }");
        assert!(has(&o, "lerp(0., 1., u)") || has(&o, "lerp(float(0), float(1), u)"), "{o}");
        assert!(has(&o, "f *= float(b)"), "{o}");
    }

    #[test]
    fn float_init_from_int_literal() {
        let o = fix("void main() { float d = 0, w; float x = -3; }");
        assert!(has(&o, "float d = 0."), "{o}");
        assert!(has(&o, "x = -3."), "{o}");
    }

    #[test]
    fn int_var_in_float_arithmetic_and_loops() {
        let o = fix("uniform float u_s; void main() { float a = 1.0; for (int i = -u_s * 10.0; i <= u_s; i++) { a += i * 0.5; } }");
        assert!(has(&o, "int i = int("), "{o}");
        assert!(has(&o, "float(i) <= u_s"), "{o}");
        assert!(has(&o, "float(i) * 0.5"), "{o}");
    }

    #[test]
    fn define_int_constant_with_float() {
        let o =
            fix("#define RES 64\nuniform float u; void main() { float f = floor(u) / u * RES; }");
        assert!(has(&o, "float(RES)"), "{o}");
    }

    #[test]
    fn truncation_broadcast_and_scalar_swizzle() {
        let o = fix("uniform sampler2D s; uniform float w; void main() { vec3 a = texture(s, vec2(0.0)); vec3 b = w; float m = texture(s, vec2(0.0)); float q = w.x; vec2 r = w.xx; }");
        assert!(has(&o, "vec3 a = texture(s, vec2(0.)).xyz"), "{o}");
        assert!(has(&o, "vec3 b = vec3(w)"), "{o}");
        assert!(has(&o, "float m = texture(s, vec2(0.)).x"), "{o}");
        assert!(has(&o, "float q = w;"), "{o}");
        assert!(has(&o, "vec2 r = vec2(w)"), "{o}");
    }

    #[test]
    fn float_modulo_and_bool_conditions() {
        let o = fix("uniform float u; void main() { float a = u % 2.0; if (u) { a = 1.0; } }");
        assert!(has(&o, "mod(u, 2.)"), "{o}");
        assert!(has(&o, "if (u != 0.)"), "{o}");
    }

    #[test]
    fn local_const_with_runtime_initializer() {
        let o = fix("uniform sampler2D s; const int N = 4; void main() { const vec4 a = texture(s, vec2(0.0)); const float k = 2.0 * float(N); float arr[N]; }");
        assert!(
            has(&o, "vec4 a = texture(") && !has(&o, "const vec4 a"),
            "{o}"
        );
        assert!(has(&o, "const float k"), "{o}");
        assert!(has(&o, "const int N"), "{o}");
    }

    #[test]
    fn matrix_element_assignment() {
        let src = "void main() { mat3 m; float d = 1.0; m[0][0] = d; vec3 c = m[1]; vec3 a[2]; a[0][1] = d; }";
        let mut tu = TranslationUnit::parse(src).unwrap();
        assert_eq!(TypeFixer::run(&mut tu), 0);
    }

    #[test]
    fn valid_shader_unchanged() {
        let src = "uniform float u; void main() { vec2 a = vec2(u); float b = a.x * 2.0; int i = 3; i += 1; }";
        let mut tu = TranslationUnit::parse(src).unwrap();
        assert_eq!(TypeFixer::run(&mut tu), 0);
    }
}

#[cfg(test)]
mod parse_probe {
    /// `MURAL_PARSE=<file> cargo test parse_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn parse_probe() {
        use glsl::parser::Parse;
        let p = std::env::var("MURAL_PARSE").unwrap();
        let src = std::fs::read_to_string(p).unwrap();
        // Body only: drop the preamble up to the first `uniform`/function after it.
        match glsl::syntax::TranslationUnit::parse(&src) {
            Ok(_) => println!("PARSE OK"),
            Err(e) => println!("PARSE ERR: {e}"),
        }
    }
}
