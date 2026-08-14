//! Recursive-descent parser for the preset-shader HLSL subset: declarations,
//! assignments, if/for/while, user helper functions, and C-like expressions
//! with swizzles, calls, casts, and ternaries.

use super::lex::Tok;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Int,
    Bool,
    Mat2,
    Mat3,
    Mat4,
    /// HLSL `float2x3` (2 rows × 3 columns) — argument-identical to WGSL's
    /// `mat2x3f` (2 columns × 3 rows) under the transposed-`mul` convention.
    Mat2x3,
}

impl Ty {
    pub fn from_name(name: &str) -> Option<Ty> {
        Some(match name {
            "float" | "half" | "double" | "float1" | "half1" | "double1" => Ty::Float,
            "float2" | "half2" | "double2" => Ty::Vec2,
            "float3" | "half3" | "double3" => Ty::Vec3,
            "float4" | "half4" | "double4" => Ty::Vec4,
            "int" | "int1" => Ty::Int,
            // Int vectors run as float vectors; declarations truncate their
            // initializer (see `decl_after_type`) to keep HLSL's float→int
            // cast semantics.
            "int2" => Ty::Vec2,
            "int3" => Ty::Vec3,
            "int4" => Ty::Vec4,
            "bool" | "bool1" => Ty::Bool,
            "float2x2" => Ty::Mat2,
            "float3x3" => Ty::Mat3,
            "float4x4" => Ty::Mat4,
            "float2x3" => Ty::Mat2x3,
            _ => return None,
        })
    }

    /// Vector component count (1 for scalars; None for matrices/bool).
    pub fn lanes(self) -> Option<u8> {
        Some(match self {
            Ty::Float | Ty::Int => 1,
            Ty::Vec2 => 2,
            Ty::Vec3 => 3,
            Ty::Vec4 => 4,
            _ => return None,
        })
    }

    pub fn vec_of(lanes: u8) -> Ty {
        match lanes {
            2 => Ty::Vec2,
            3 => Ty::Vec3,
            4 => Ty::Vec4,
            _ => Ty::Float,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Expr {
    Num {
        text: String,
        is_float: bool,
    },
    Ident(String),
    /// `a.xyz` / `a.rgb`.
    Member(Box<Expr>, String),
    Call(String, Vec<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `(float3)x` C-style cast.
    Cast(Ty, Box<Expr>),
    Index(Box<Expr>, Box<Expr>),
}

/// One declared name: `x`, `x = e`, or `x[4] = {..}` (fixed-size array).
#[derive(Debug, Clone)]
pub struct Declarator {
    pub name: String,
    pub arr: Option<u32>,
    pub init: Option<Expr>,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    /// `float3 a = e, b = e2;` (init optional).
    Decl(Ty, Vec<Declarator>),
    /// `lhs op= rhs` — op is "" for plain `=`; lhs is Ident or Member.
    Assign(Expr, &'static str, Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    For(Box<Stmt>, Expr, Box<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    Return(Option<Expr>),
    /// Bare expression statement (e.g. a call).
    Expr(Expr),
    Block(Vec<Stmt>),
}

/// A user-defined helper function from the preamble.
#[derive(Debug, Clone)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<(Ty, String)>,
    pub ret: Ty,
    pub body: Vec<Stmt>,
}

/// Parsed shader text: preamble globals + functions, then the body block.
#[derive(Debug, Clone, Default)]
pub struct Shader {
    pub globals: Vec<Stmt>,
    pub fns: Vec<FnDef>,
    pub body: Vec<Stmt>,
}

pub struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    pub fn new(toks: Vec<Tok>) -> Self {
        Self { toks, pos: 0 }
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn peek2(&self) -> Option<&Tok> {
        self.toks.get(self.pos + 1)
    }

    fn next(&mut self) -> Result<Tok, String> {
        let t = self.toks.get(self.pos).cloned().ok_or("unexpected end")?;
        self.pos += 1;
        Ok(t)
    }

    fn eat_punct(&mut self, p: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Punct(q)) if *q == p) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, p: &str) -> Result<(), String> {
        if self.eat_punct(p) {
            Ok(())
        } else {
            Err(format!("expected {p:?}, found {:?}", self.peek()))
        }
    }

    fn ident(&mut self) -> Result<String, String> {
        match self.next()? {
            Tok::Ident(s) => Ok(s),
            t => Err(format!("expected identifier, found {t:?}")),
        }
    }

    /// Parse the whole shader: `shader_body` splits preamble from body.
    pub fn parse_shader(&mut self) -> Result<Shader, String> {
        let mut sh = Shader::default();
        // Preamble items until the `shader_body` marker.
        loop {
            match self.peek() {
                None => return Err("no shader_body block found".into()),
                Some(Tok::Ident(s)) if s == "shader_body" => {
                    self.pos += 1;
                    break;
                }
                Some(Tok::Punct(";")) => {
                    self.pos += 1;
                }
                _ => {
                    // `const` is a no-op qualifier.
                    if matches!(self.peek(), Some(Tok::Ident(s)) if s == "const" || s == "static") {
                        self.pos += 1;
                        continue;
                    }
                    let Some(Tok::Ident(tyname)) = self.peek().cloned() else {
                        return Err(format!("unexpected preamble token {:?}", self.peek()));
                    };
                    // Sampler/texture declarations bind preset textures by
                    // name; the declaration itself carries no information.
                    if matches!(
                        tyname.as_str(),
                        "sampler" | "sampler2D" | "sampler3D" | "texture" | "Texture2D"
                    ) {
                        while !self.eat_punct(";") {
                            if self.next().is_err() {
                                return Err("unterminated sampler declaration".into());
                            }
                        }
                        continue;
                    }
                    let Some(ty) = Ty::from_name(&tyname) else {
                        return Err(format!("unknown preamble type {tyname:?}"));
                    };
                    // Function definition or global declaration?
                    if matches!(self.peek2(), Some(Tok::Ident(_)))
                        && matches!(self.toks.get(self.pos + 2), Some(Tok::Punct("(")))
                    {
                        self.pos += 1;
                        let name = self.ident()?;
                        self.expect("(")?;
                        let mut params = Vec::new();
                        if !self.eat_punct(")") {
                            loop {
                                // Optional `in`/`const` qualifiers.
                                while matches!(self.peek(), Some(Tok::Ident(s)) if s == "in" || s == "const")
                                {
                                    self.pos += 1;
                                }
                                let pt =
                                    Ty::from_name(&self.ident()?).ok_or("unknown param type")?;
                                let pn = self.ident()?;
                                params.push((pt, pn));
                                if !self.eat_punct(",") {
                                    break;
                                }
                            }
                            self.expect(")")?;
                        }
                        let body = self.block()?;
                        sh.fns.push(FnDef {
                            name,
                            params,
                            ret: ty,
                            body,
                        });
                    } else {
                        self.pos += 1;
                        let d = self.decl_after_type(ty)?;
                        sh.globals.push(d);
                    }
                }
            }
        }
        sh.body = self.block()?;
        Ok(sh)
    }

    /// `{ stmt* }`.
    fn block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat_punct("}") {
            if self.peek().is_none() {
                return Err("unclosed block".into());
            }
            out.push(self.stmt()?);
        }
        Ok(out)
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        if self.eat_punct(";") {
            return Ok(Stmt::Block(Vec::new()));
        }
        if matches!(self.peek(), Some(Tok::Punct("{"))) {
            return Ok(Stmt::Block(self.block()?));
        }
        if let Some(Tok::Ident(kw)) = self.peek().cloned() {
            match kw.as_str() {
                "if" => {
                    self.pos += 1;
                    self.expect("(")?;
                    let cond = self.expr()?;
                    self.expect(")")?;
                    let then = self.stmt_or_block()?;
                    let els = if matches!(self.peek(), Some(Tok::Ident(s)) if s == "else") {
                        self.pos += 1;
                        self.stmt_or_block()?
                    } else {
                        Vec::new()
                    };
                    return Ok(Stmt::If(cond, then, els));
                }
                "for" => {
                    self.pos += 1;
                    self.expect("(")?;
                    let init = self.stmt()?; // consumes its `;`
                    let cond = self.expr()?;
                    self.expect(";")?;
                    let inc = self.simple_stmt_no_semi()?;
                    self.expect(")")?;
                    let body = self.stmt_or_block()?;
                    return Ok(Stmt::For(Box::new(init), cond, Box::new(inc), body));
                }
                "while" => {
                    self.pos += 1;
                    self.expect("(")?;
                    let cond = self.expr()?;
                    self.expect(")")?;
                    let body = self.stmt_or_block()?;
                    return Ok(Stmt::While(cond, body));
                }
                "return" => {
                    self.pos += 1;
                    if self.eat_punct(";") {
                        return Ok(Stmt::Return(None));
                    }
                    let e = self.expr()?;
                    self.expect(";")?;
                    return Ok(Stmt::Return(Some(e)));
                }
                "const" | "static" => {
                    self.pos += 1;
                    return self.stmt();
                }
                _ => {}
            }
            // Declaration: type name ...
            if let Some(ty) = Ty::from_name(&kw)
                && matches!(self.peek2(), Some(Tok::Ident(_)))
            {
                let int_vec = kw.starts_with("int") && ty.lanes().is_some_and(|l| l > 1);
                self.pos += 1;
                let stmt = self.decl_after_type(ty)?;
                // `int2 k = e` truncates like HLSL's float→int cast.
                if int_vec && let Stmt::Decl(ty, mut decls) = stmt {
                    for d in &mut decls {
                        if let Some(e) = d.init.take() {
                            d.init = Some(Expr::Call("trunc".into(), vec![e]));
                        }
                    }
                    return Ok(Stmt::Decl(ty, decls));
                }
                return Ok(stmt);
            }
        }
        let mut chain = vec![self.simple_stmt_no_semi()?];
        // fxc accepts the comma operator between statements: `a = x, b = y;`.
        while self.eat_punct(",") {
            chain.push(self.simple_stmt_no_semi()?);
        }
        self.expect(";")?;
        Ok(if chain.len() == 1 {
            chain.pop().unwrap()
        } else {
            Stmt::Block(chain)
        })
    }

    fn stmt_or_block(&mut self) -> Result<Vec<Stmt>, String> {
        if matches!(self.peek(), Some(Tok::Punct("{"))) {
            self.block()
        } else {
            Ok(vec![self.stmt()?])
        }
    }

    /// Declarators after the type keyword: `a = e, b, c = e2 ;` — each name
    /// optionally with a fixed array size (`w[4]`).
    fn decl_after_type(&mut self, ty: Ty) -> Result<Stmt, String> {
        let mut decls = Vec::new();
        loop {
            let name = self.ident()?;
            let arr = if self.eat_punct("[") {
                let n = match self.next()? {
                    Tok::Num {
                        text,
                        is_float: false,
                    } => text
                        .parse::<u32>()
                        .map_err(|_| format!("bad array size {text:?}"))?,
                    t => return Err(format!("array size must be an int literal, found {t:?}")),
                };
                if n == 0 || n > 256 {
                    return Err(format!("unsupported array size {n}"));
                }
                self.expect("]")?;
                Some(n)
            } else {
                None
            };
            let init = if self.eat_punct("=") {
                if self.eat_punct("{") {
                    // Brace initializer list: {a, b, ...} — constructor sugar.
                    let mut items = Vec::new();
                    loop {
                        items.push(self.expr()?);
                        if !self.eat_punct(",") {
                            break;
                        }
                        // Tolerate a trailing comma before '}'.
                        if matches!(self.peek(), Some(Tok::Punct("}"))) {
                            break;
                        }
                    }
                    self.expect("}")?;
                    Some(Expr::Call("__braces".into(), items))
                } else {
                    Some(self.expr()?)
                }
            } else {
                None
            };
            decls.push(Declarator { name, arr, init });
            if !self.eat_punct(",") {
                break;
            }
        }
        self.expect(";")?;
        Ok(Stmt::Decl(ty, decls))
    }

    /// Assignment / expression / increment, without the trailing `;`.
    fn simple_stmt_no_semi(&mut self) -> Result<Stmt, String> {
        let start = self.pos;
        let lhs = self.expr_unary_postfix()?;
        let op = match self.peek() {
            Some(Tok::Punct("=")) => "",
            Some(Tok::Punct("+=")) => "+",
            Some(Tok::Punct("-=")) => "-",
            Some(Tok::Punct("*=")) => "*",
            Some(Tok::Punct("/=")) => "/",
            Some(Tok::Punct("++")) => {
                self.pos += 1;
                return Ok(Stmt::Assign(
                    lhs.clone(),
                    "+",
                    Expr::Num {
                        text: "1".into(),
                        is_float: false,
                    },
                ));
            }
            Some(Tok::Punct("--")) => {
                self.pos += 1;
                return Ok(Stmt::Assign(
                    lhs.clone(),
                    "-",
                    Expr::Num {
                        text: "1".into(),
                        is_float: false,
                    },
                ));
            }
            _ => {
                if matches!(self.peek(), Some(Tok::Punct(";" | "," | "}")) | None) {
                    return Ok(Stmt::Expr(lhs));
                }
                // A bare expression statement continuing past the
                // unary/postfix prefix — e.g. `1 - ret*(1-ret);`, a no-op
                // fxc accepted. Reparse as a full expression.
                self.pos = start;
                return Ok(Stmt::Expr(self.expr()?));
            }
        };
        self.pos += 1;
        let rhs = self.expr()?;
        Ok(Stmt::Assign(lhs, op, rhs))
    }

    // --- expressions (precedence climbing) --------------------------------

    pub fn expr(&mut self) -> Result<Expr, String> {
        self.ternary()
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        let c = self.binary(0)?;
        if self.eat_punct("?") {
            let a = self.expr()?;
            self.expect(":")?;
            let b = self.ternary()?;
            return Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, min_prec: u8) -> Result<Expr, String> {
        let mut lhs = self.expr_unary_postfix()?;
        loop {
            let (op, prec): (&'static str, u8) = match self.peek() {
                Some(Tok::Punct("||")) => ("||", 1),
                Some(Tok::Punct("&&")) => ("&&", 2),
                Some(Tok::Punct("==")) => ("==", 3),
                Some(Tok::Punct("!=")) => ("!=", 3),
                Some(Tok::Punct("<")) => ("<", 4),
                Some(Tok::Punct(">")) => (">", 4),
                Some(Tok::Punct("<=")) => ("<=", 4),
                Some(Tok::Punct(">=")) => (">=", 4),
                Some(Tok::Punct("+")) => ("+", 5),
                Some(Tok::Punct("-")) => ("-", 5),
                Some(Tok::Punct("*")) => ("*", 6),
                Some(Tok::Punct("/")) => ("/", 6),
                Some(Tok::Punct("%")) => ("%", 6),
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            self.pos += 1;
            let rhs = self.binary(prec + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn expr_unary_postfix(&mut self) -> Result<Expr, String> {
        if self.eat_punct("-") {
            return Ok(Expr::Unary("-", Box::new(self.expr_unary_postfix()?)));
        }
        if self.eat_punct("!") {
            return Ok(Expr::Unary("!", Box::new(self.expr_unary_postfix()?)));
        }
        if self.eat_punct("+") {
            return self.expr_unary_postfix();
        }
        let mut e = self.primary()?;
        loop {
            if self.eat_punct(".") {
                let m = self.ident()?;
                e = Expr::Member(Box::new(e), m);
            } else if self.eat_punct("[") {
                let idx = self.expr()?;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(idx));
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.next()? {
            Tok::Num { text, is_float } => Ok(Expr::Num { text, is_float }),
            Tok::Punct("(") => {
                // C-style cast `(float3) expr`?
                if let Some(Tok::Ident(name)) = self.peek()
                    && let Some(ty) = Ty::from_name(name)
                    && matches!(self.peek2(), Some(Tok::Punct(")")))
                {
                    self.pos += 2;
                    let e = self.expr_unary_postfix()?;
                    return Ok(Expr::Cast(ty, Box::new(e)));
                }
                let mut e = self.expr()?;
                // fxc's comma operator inside parens: value is the last expr.
                while self.eat_punct(",") {
                    e = self.expr()?;
                }
                self.expect(")")?;
                Ok(e)
            }
            Tok::Ident(name) => {
                if self.eat_punct("(") {
                    let mut args = Vec::new();
                    if !self.eat_punct(")") {
                        loop {
                            args.push(self.expr()?);
                            if !self.eat_punct(",") {
                                break;
                            }
                        }
                        self.expect(")")?;
                    }
                    Ok(Expr::Call(name, args))
                } else {
                    Ok(Expr::Ident(name))
                }
            }
            t => Err(format!("unexpected token {t:?}")),
        }
    }
}
