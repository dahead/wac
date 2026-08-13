//! A reimplementation of `ns-eel`, the expression language Nullsoft's
//! visualizers script with — AVS uses it for Superscope, Dynamic Movement,
//! Dynamic Shift, Dynamic Distance Color Mod, etc.; MilkDrop for its
//! per-frame/per-pixel preset equations. Shared by the `avs` and `milkdrop`
//! plugin crates.
//!
//! The original is a tiny x86 JIT; this is a tree-walking interpreter over
//! `f64`. A [`Context`] owns the shared, case-insensitive variable registers and
//! `megabuf` memory for one component (whose `init`/`frame`/`beat`/`point` code
//! blocks all share state). Compile each block once into a [`Program`], then
//! run them against the live [`VisData`].
//!
//! Supported: numbers, variables, `=` (and `+=`/`-=`/`*=`/`/=`) assignment,
//! arithmetic + `%`, comparison, `&&`/`||`, bitwise `&`/`|`, unary `-`/`!`,
//! `;`-sequenced blocks, and the AVS builtin functions (`if`, `loop`, `while`,
//! `exec2`/`exec3`, `assign`, `equal`/`above`/`below`, `min`/`max`, the math
//! library, `band`/`bor`/`bnot`, `sigmoid`, `rand`, `megabuf`/`gmegabuf`,
//! `getosc`/`getspec`).

use std::collections::HashMap;

use vis_api::{VIS_POINTS, VisData};

const LOOP_CAP: usize = 1 << 20;

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    // operators / punctuation
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    AndAnd,
    OrOr,
    Amp,
    Pipe,
    Bang,
    LParen,
    RParen,
    Comma,
    Semi,
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i] as char;
        match c {
            c if c.is_whitespace() => i += 1,
            // line + block comments (AVS presets use both `//` and `/* */`)
            '/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            '/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            '0'..='9' | '.' => {
                let start = i;
                while i < b.len()
                    && ((b[i] as char).is_ascii_digit()
                        || b[i] == b'.'
                        || b[i] == b'e'
                        || b[i] == b'E'
                        || ((b[i] == b'+' || b[i] == b'-')
                            && (b[i - 1] == b'e' || b[i - 1] == b'E')))
                {
                    i += 1;
                }
                let s = &src[start..i];
                let n: f64 = s.parse().map_err(|_| format!("bad number `{s}`"))?;
                out.push(Tok::Num(n));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < b.len() && {
                    let ch = b[i] as char;
                    ch.is_ascii_alphanumeric() || ch == '_'
                } {
                    i += 1;
                }
                out.push(Tok::Ident(src[start..i].to_ascii_lowercase()));
            }
            _ => {
                let two = if i + 1 < b.len() { &src[i..i + 2] } else { "" };
                let (tok, len) = match two {
                    "+=" => (Tok::PlusEq, 2),
                    "-=" => (Tok::MinusEq, 2),
                    "*=" => (Tok::StarEq, 2),
                    "/=" => (Tok::SlashEq, 2),
                    "==" => (Tok::Eq, 2),
                    "!=" => (Tok::Ne, 2),
                    "<=" => (Tok::Le, 2),
                    ">=" => (Tok::Ge, 2),
                    "&&" => (Tok::AndAnd, 2),
                    "||" => (Tok::OrOr, 2),
                    _ => {
                        let t = match c {
                            '+' => Tok::Plus,
                            '-' => Tok::Minus,
                            '*' => Tok::Star,
                            '/' => Tok::Slash,
                            '%' => Tok::Percent,
                            '=' => Tok::Assign,
                            '<' => Tok::Lt,
                            '>' => Tok::Gt,
                            '&' => Tok::Amp,
                            '|' => Tok::Pipe,
                            '!' => Tok::Bang,
                            '(' => Tok::LParen,
                            ')' => Tok::RParen,
                            ',' => Tok::Comma,
                            ';' => Tok::Semi,
                            _ => return Err(format!("unexpected char `{c}`")),
                        };
                        (t, 1)
                    }
                };
                out.push(tok);
                i += len;
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,
    BAnd,
    BOr,
}

#[derive(Debug, Clone)]
enum Node {
    Num(f64),
    Var(usize),
    Assign(usize, Box<Node>),
    OpAssign(usize, BinOp, Box<Node>),
    Neg(Box<Node>),
    Not(Box<Node>),
    Bin(BinOp, Box<Node>, Box<Node>),
    /// `megabuf(i)` (global=false) / `gmegabuf(i)` read.
    MemGet {
        global: bool,
        idx: Box<Node>,
    },
    /// `megabuf(i) = v` write.
    MemSet {
        global: bool,
        idx: Box<Node>,
        val: Box<Node>,
    },
    If(Box<Node>, Box<Node>, Box<Node>),
    Loop(Box<Node>, Box<Node>),
    While(Box<Node>),
    Block(Vec<Node>),
    GetOsc {
        band: Box<Node>,
        ch: Box<Node>,
        spec: bool,
    },
    Call1(fn(f64) -> f64, Box<Node>),
    Call2(fn(f64, f64) -> f64, Box<Node>, Box<Node>),
}

/// A compiled code block.
#[derive(Debug, Clone)]
pub struct Program(Node);

// ---------------------------------------------------------------------------
// Context (symbol table + memory) and parser
// ---------------------------------------------------------------------------

/// Sparse `megabuf` memory: 64 K-slot pages allocated on first write, like the
/// original ns-eel (128 pages × 65 536 = its 8 M-slot address space). A flat
/// page-indexed lookup replaces the previous `HashMap<u32, f64>` — presets
/// that hit `megabuf` from point code paid a hash per access, ×576 points
/// ×30 fps.
#[derive(Debug, Default)]
struct MegaBuf {
    pages: Vec<Option<Box<[f64; MegaBuf::PAGE]>>>,
}

impl MegaBuf {
    const PAGE: usize = 1 << 16;
    /// ns-eel's megabuf address space: 128 pages.
    const MAX_PAGES: usize = 128;

    #[inline]
    fn get(&self, idx: u32) -> f64 {
        let (page, slot) = (idx as usize / Self::PAGE, idx as usize % Self::PAGE);
        match self.pages.get(page) {
            Some(Some(p)) => p[slot],
            _ => 0.0,
        }
    }

    fn set(&mut self, idx: u32, v: f64) {
        let (page, slot) = (idx as usize / Self::PAGE, idx as usize % Self::PAGE);
        if page >= Self::MAX_PAGES {
            return; // out of the emulated address space — ns-eel ignores it too
        }
        if page >= self.pages.len() {
            self.pages.resize_with(page + 1, || None);
        }
        let p = self.pages[page].get_or_insert_with(|| Box::new([0.0; Self::PAGE]));
        p[slot] = v;
    }

    fn clear(&mut self) {
        self.pages.clear();
    }
}

/// Per-component evaluation context: variable registers + `megabuf` memory,
/// shared across that component's compiled code blocks.
#[derive(Debug, Default)]
pub struct Context {
    names: HashMap<String, usize>,
    pub vars: Vec<f64>,
    mem: MegaBuf,
    gmem: MegaBuf,
    rng: u64,
}

/// Handle to a variable register inside a [`Context`].
#[derive(Debug, Clone, Copy)]
pub struct VarRef(pub usize);

impl Context {
    pub fn new() -> Self {
        Self {
            rng: 0x2545_F491_4F6C_DD1D,
            ..Default::default()
        }
    }

    /// Resolve (creating if needed) a named variable register.
    pub fn var(&mut self, name: &str) -> VarRef {
        let name = name.to_ascii_lowercase();
        if let Some(&i) = self.names.get(&name) {
            return VarRef(i);
        }
        let i = self.vars.len();
        self.vars.push(0.0);
        self.names.insert(name, i);
        VarRef(i)
    }

    #[inline]
    pub fn get(&self, v: VarRef) -> f64 {
        self.vars[v.0]
    }
    #[inline]
    pub fn set(&mut self, v: VarRef, x: f64) {
        self.vars[v.0] = x;
    }

    /// Reset all registers and local memory (between presets).
    pub fn clear_state(&mut self) {
        for v in &mut self.vars {
            *v = 0.0;
        }
        self.mem.clear();
    }

    /// Parse + compile a code block against this context's symbol table.
    pub fn compile(&mut self, src: &str) -> Result<Program, String> {
        let toks = lex(src)?;
        let mut p = Parser {
            toks,
            pos: 0,
            ctx: self,
        };
        let node = p.parse_block_until_eof()?;
        Ok(Program(node))
    }

    /// Execute a compiled block, returning the value of its last expression.
    pub fn exec(&mut self, prog: &Program, data: &VisData) -> f64 {
        eval(&prog.0, self, data)
    }

    fn next_rand(&mut self) -> f64 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (v >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    ctx: &'a mut Context,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, t: &Tok) -> Result<(), String> {
        if self.eat(t) {
            Ok(())
        } else {
            Err(format!("expected {t:?}, found {:?}", self.peek()))
        }
    }

    /// Top-level block: `;`-separated statements until end of input.
    fn parse_block_until_eof(&mut self) -> Result<Node, String> {
        let mut stmts = Vec::new();
        while self.peek().is_some() {
            // tolerate leading/trailing/empty `;`
            if self.eat(&Tok::Semi) {
                continue;
            }
            stmts.push(self.parse_assign()?);
            if !self.eat(&Tok::Semi) && self.peek().is_some() {
                return Err(format!("expected `;`, found {:?}", self.peek()));
            }
        }
        Ok(Node::Block(stmts))
    }

    fn parse_assign(&mut self) -> Result<Node, String> {
        let lhs = self.parse_or()?;
        let op = match self.peek() {
            Some(Tok::Assign) => None,
            Some(Tok::PlusEq) => Some(BinOp::Add),
            Some(Tok::MinusEq) => Some(BinOp::Sub),
            Some(Tok::StarEq) => Some(BinOp::Mul),
            Some(Tok::SlashEq) => Some(BinOp::Div),
            _ => return Ok(lhs),
        };
        self.pos += 1;
        let rhs = self.parse_assign()?;
        match lhs {
            Node::Var(i) => Ok(match op {
                None => Node::Assign(i, Box::new(rhs)),
                Some(o) => Node::OpAssign(i, o, Box::new(rhs)),
            }),
            Node::MemGet { global, idx } if op.is_none() => Ok(Node::MemSet {
                global,
                idx,
                val: Box::new(rhs),
            }),
            _ => Err("invalid assignment target".into()),
        }
    }

    fn parse_or(&mut self) -> Result<Node, String> {
        let mut n = self.parse_and()?;
        while self.eat(&Tok::OrOr) {
            n = Node::Bin(BinOp::Or, Box::new(n), Box::new(self.parse_and()?));
        }
        Ok(n)
    }
    fn parse_and(&mut self) -> Result<Node, String> {
        let mut n = self.parse_bitor()?;
        while self.eat(&Tok::AndAnd) {
            n = Node::Bin(BinOp::And, Box::new(n), Box::new(self.parse_bitor()?));
        }
        Ok(n)
    }
    fn parse_bitor(&mut self) -> Result<Node, String> {
        let mut n = self.parse_bitand()?;
        while self.eat(&Tok::Pipe) {
            n = Node::Bin(BinOp::BOr, Box::new(n), Box::new(self.parse_bitand()?));
        }
        Ok(n)
    }
    fn parse_bitand(&mut self) -> Result<Node, String> {
        let mut n = self.parse_cmp()?;
        while self.eat(&Tok::Amp) {
            n = Node::Bin(BinOp::BAnd, Box::new(n), Box::new(self.parse_cmp()?));
        }
        Ok(n)
    }
    fn parse_cmp(&mut self) -> Result<Node, String> {
        let mut n = self.parse_add()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Eq) => BinOp::Eq,
                Some(Tok::Ne) => BinOp::Ne,
                Some(Tok::Lt) => BinOp::Lt,
                Some(Tok::Gt) => BinOp::Gt,
                Some(Tok::Le) => BinOp::Le,
                Some(Tok::Ge) => BinOp::Ge,
                _ => break,
            };
            self.pos += 1;
            n = Node::Bin(op, Box::new(n), Box::new(self.parse_add()?));
        }
        Ok(n)
    }
    fn parse_add(&mut self) -> Result<Node, String> {
        let mut n = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => BinOp::Add,
                Some(Tok::Minus) => BinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            n = Node::Bin(op, Box::new(n), Box::new(self.parse_mul()?));
        }
        Ok(n)
    }
    fn parse_mul(&mut self) -> Result<Node, String> {
        let mut n = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => BinOp::Mul,
                Some(Tok::Slash) => BinOp::Div,
                Some(Tok::Percent) => BinOp::Mod,
                _ => break,
            };
            self.pos += 1;
            n = Node::Bin(op, Box::new(n), Box::new(self.parse_unary()?));
        }
        Ok(n)
    }
    fn parse_unary(&mut self) -> Result<Node, String> {
        if self.eat(&Tok::Minus) {
            return Ok(Node::Neg(Box::new(self.parse_unary()?)));
        }
        if self.eat(&Tok::Bang) {
            return Ok(Node::Not(Box::new(self.parse_unary()?)));
        }
        if self.eat(&Tok::Plus) {
            return self.parse_unary();
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Node, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Node::Num(n)),
            Some(Tok::LParen) => {
                // parenthesised `(a; b; c)` block — value is the last.
                let mut stmts = vec![self.parse_assign()?];
                while self.eat(&Tok::Semi) {
                    if self.peek() == Some(&Tok::RParen) {
                        break;
                    }
                    stmts.push(self.parse_assign()?);
                }
                self.expect(&Tok::RParen)?;
                Ok(if stmts.len() == 1 {
                    stmts.pop().unwrap()
                } else {
                    Node::Block(stmts)
                })
            }
            Some(Tok::Ident(name)) => {
                if self.eat(&Tok::LParen) {
                    self.parse_call(&name)
                } else {
                    Ok(Node::Var(self.ctx.var(&name).0))
                }
            }
            other => Err(format!("unexpected token {other:?}")),
        }
    }

    fn parse_args(&mut self) -> Result<Vec<Node>, String> {
        let mut args = Vec::new();
        if self.peek() == Some(&Tok::RParen) {
            self.pos += 1;
            return Ok(args);
        }
        loop {
            // Each argument is a `;`-sequenced block (e.g. `loop(n, a=1; b=2)`),
            // ending at the next top-level `,` or `)`.
            let mut stmts = vec![self.parse_assign()?];
            while self.peek() == Some(&Tok::Semi) {
                self.pos += 1;
                if matches!(self.peek(), Some(Tok::RParen) | Some(Tok::Comma) | None) {
                    break;
                }
                stmts.push(self.parse_assign()?);
            }
            args.push(if stmts.len() == 1 {
                stmts.pop().unwrap()
            } else {
                Node::Block(stmts)
            });
            if self.eat(&Tok::Comma) {
                continue;
            }
            self.expect(&Tok::RParen)?;
            break;
        }
        Ok(args)
    }

    fn parse_call(&mut self, name: &str) -> Result<Node, String> {
        let args = self.parse_args()?;
        let n = args.len();
        let arg = |i: usize| Box::new(args[i].clone());
        let want = |k: usize| -> Result<(), String> {
            if n == k {
                Ok(())
            } else {
                Err(format!("`{name}` expects {k} args, got {n}"))
            }
        };
        match name {
            "if" => {
                want(3)?;
                Ok(Node::If(arg(0), arg(1), arg(2)))
            }
            "loop" => {
                want(2)?;
                Ok(Node::Loop(arg(0), arg(1)))
            }
            "while" => {
                want(1)?;
                Ok(Node::While(arg(0)))
            }
            "exec2" => {
                want(2)?;
                Ok(Node::Block(args))
            }
            "exec3" => {
                want(3)?;
                Ok(Node::Block(args))
            }
            "assign" => {
                want(2)?;
                match &args[0] {
                    Node::Var(i) => Ok(Node::Assign(*i, arg(1))),
                    _ => Err("assign() target must be a variable".into()),
                }
            }
            "megabuf" => {
                want(1)?;
                Ok(Node::MemGet {
                    global: false,
                    idx: arg(0),
                })
            }
            "gmegabuf" => {
                want(1)?;
                Ok(Node::MemGet {
                    global: true,
                    idx: arg(0),
                })
            }
            // `width` (arg 1) is a band-averaging window we don't model yet.
            "getosc" => {
                want(3)?;
                Ok(Node::GetOsc {
                    band: arg(0),
                    ch: arg(2),
                    spec: false,
                })
            }
            "getspec" => {
                want(3)?;
                Ok(Node::GetOsc {
                    band: arg(0),
                    ch: arg(2),
                    spec: true,
                })
            }
            "equal" => {
                want(2)?;
                Ok(Node::Bin(BinOp::Eq, arg(0), arg(1)))
            }
            "above" => {
                want(2)?;
                Ok(Node::Bin(BinOp::Gt, arg(0), arg(1)))
            }
            "below" => {
                want(2)?;
                Ok(Node::Bin(BinOp::Lt, arg(0), arg(1)))
            }
            "band" => {
                want(2)?;
                Ok(Node::Bin(BinOp::And, arg(0), arg(1)))
            }
            "bor" => {
                want(2)?;
                Ok(Node::Bin(BinOp::Or, arg(0), arg(1)))
            }
            "bnot" => {
                want(1)?;
                Ok(Node::Not(arg(0)))
            }
            // two-arg math
            "min" => {
                want(2)?;
                Ok(Node::Call2(f64::min, arg(0), arg(1)))
            }
            "max" => {
                want(2)?;
                Ok(Node::Call2(f64::max, arg(0), arg(1)))
            }
            "pow" => {
                want(2)?;
                Ok(Node::Call2(f64::powf, arg(0), arg(1)))
            }
            "atan2" => {
                want(2)?;
                Ok(Node::Call2(f64::atan2, arg(0), arg(1)))
            }
            "sigmoid" => {
                want(2)?;
                Ok(Node::Call2(sigmoid, arg(0), arg(1)))
            }
            // one-arg math
            "sin" => one(f64::sin, args, name),
            "cos" => one(f64::cos, args, name),
            "tan" => one(f64::tan, args, name),
            "asin" => one(f64::asin, args, name),
            "acos" => one(f64::acos, args, name),
            "atan" => one(f64::atan, args, name),
            "sqrt" => one(|x| x.max(0.0).sqrt(), args, name),
            "sqr" => one(|x| x * x, args, name),
            "invsqrt" => one(|x| 1.0 / x.max(1e-12).sqrt(), args, name),
            "abs" => one(f64::abs, args, name),
            "exp" => one(f64::exp, args, name),
            "log" => one(|x| x.max(1e-12).ln(), args, name),
            "log10" => one(|x| x.max(1e-12).log10(), args, name),
            "floor" | "int" => one(f64::floor, args, name),
            "ceil" => one(f64::ceil, args, name),
            "sign" => one(f64::signum_zero, args, name),
            "rand" => {
                want(1)?;
                // marker: rand handled specially via a Call1 sentinel
                Ok(Node::Call1(rand_marker, arg(0)))
            }
            _ => Err(format!("unknown function `{name}`")),
        }
    }
}

fn one(f: fn(f64) -> f64, args: Vec<Node>, name: &str) -> Result<Node, String> {
    if args.len() != 1 {
        return Err(format!("`{name}` expects 1 arg, got {}", args.len()));
    }
    Ok(Node::Call1(f, Box::new(args.into_iter().next().unwrap())))
}

fn sigmoid(x: f64, c: f64) -> f64 {
    1.0 / (1.0 + (-x * c).exp())
}

/// Sentinel pointer identity used to mark `rand(n)` in [`Node::Call1`].
fn rand_marker(_: f64) -> f64 {
    0.0
}

trait SignumZero {
    fn signum_zero(self) -> f64;
}
impl SignumZero for f64 {
    fn signum_zero(self) -> f64 {
        if self > 0.0 {
            1.0
        } else if self < 0.0 {
            -1.0
        } else {
            0.0
        }
    }
}

// ---------------------------------------------------------------------------
// Evaluator
// ---------------------------------------------------------------------------

#[inline]
fn truthy(x: f64) -> bool {
    x.abs() > 1e-9
}

fn osc_value(data: &VisData, band: f64, ch: f64, spec: bool) -> f64 {
    // AVS getosc/getspec: band in [-1,1] (osc) or [0,1] (spec); channel
    // 0=left,1=right,2=center. Returns ~[-1,1] for osc, [0,1] for spec.
    let pick = |arr: &[[u8; VIS_POINTS]; 2]| -> f64 {
        let idx = if spec {
            (band.clamp(0.0, 1.0) * (VIS_POINTS as f64 - 1.0)) as usize
        } else {
            (((band.clamp(-1.0, 1.0) + 1.0) * 0.5) * (VIS_POINTS as f64 - 1.0)) as usize
        };
        let chi = ch as i64;
        let raw = match chi {
            0 => arr[0][idx] as f64,
            1 => arr[1][idx] as f64,
            _ => (arr[0][idx] as f64 + arr[1][idx] as f64) * 0.5,
        };
        if spec {
            raw / 255.0
        } else {
            (raw - 128.0) / 128.0
        }
    };
    if spec {
        pick(&data.spectrum)
    } else {
        pick(&data.waveform)
    }
}

fn eval(node: &Node, ctx: &mut Context, data: &VisData) -> f64 {
    match node {
        Node::Num(n) => *n,
        Node::Var(i) => ctx.vars[*i],
        Node::Assign(i, e) => {
            let v = eval(e, ctx, data);
            ctx.vars[*i] = v;
            v
        }
        Node::OpAssign(i, op, e) => {
            let rhs = eval(e, ctx, data);
            let v = apply(*op, ctx.vars[*i], rhs);
            ctx.vars[*i] = v;
            v
        }
        Node::Neg(e) => -eval(e, ctx, data),
        Node::Not(e) => {
            if truthy(eval(e, ctx, data)) {
                0.0
            } else {
                1.0
            }
        }
        Node::Bin(op, a, b) => match op {
            // short-circuit logicals
            BinOp::And => {
                if truthy(eval(a, ctx, data)) && truthy(eval(b, ctx, data)) {
                    1.0
                } else {
                    0.0
                }
            }
            BinOp::Or => {
                if truthy(eval(a, ctx, data)) || truthy(eval(b, ctx, data)) {
                    1.0
                } else {
                    0.0
                }
            }
            _ => {
                let x = eval(a, ctx, data);
                let y = eval(b, ctx, data);
                apply(*op, x, y)
            }
        },
        Node::MemGet { global, idx } => {
            let i = eval(idx, ctx, data).max(0.0) as u32;
            let m = if *global { &ctx.gmem } else { &ctx.mem };
            m.get(i)
        }
        Node::MemSet { global, idx, val } => {
            let i = eval(idx, ctx, data).max(0.0) as u32;
            let v = eval(val, ctx, data);
            if *global {
                ctx.gmem.set(i, v);
            } else {
                ctx.mem.set(i, v);
            }
            v
        }
        Node::If(c, t, f) => {
            if truthy(eval(c, ctx, data)) {
                eval(t, ctx, data)
            } else {
                eval(f, ctx, data)
            }
        }
        Node::Loop(count, body) => {
            let n = (eval(count, ctx, data) as i64).clamp(0, LOOP_CAP as i64);
            let mut last = 0.0;
            for _ in 0..n {
                last = eval(body, ctx, data);
            }
            last
        }
        Node::While(body) => {
            let mut iters = 0;
            loop {
                let v = eval(body, ctx, data);
                iters += 1;
                if !truthy(v) || iters >= LOOP_CAP {
                    break v;
                }
            }
        }
        Node::Block(stmts) => {
            let mut last = 0.0;
            for s in stmts {
                last = eval(s, ctx, data);
            }
            last
        }
        Node::GetOsc { band, ch, spec } => {
            let b = eval(band, ctx, data);
            let c = eval(ch, ctx, data);
            osc_value(data, b, c, *spec)
        }
        Node::Call1(f, a) => {
            let x = eval(a, ctx, data);
            if (*f as *const ()) == (rand_marker as *const ()) {
                ctx.next_rand() * x
            } else {
                f(x)
            }
        }
        Node::Call2(f, a, b) => {
            let x = eval(a, ctx, data);
            let y = eval(b, ctx, data);
            f(x, y)
        }
    }
}

#[inline]
fn apply(op: BinOp, x: f64, y: f64) -> f64 {
    match op {
        BinOp::Add => x + y,
        BinOp::Sub => x - y,
        BinOp::Mul => x * y,
        BinOp::Div => {
            if y == 0.0 {
                0.0
            } else {
                x / y
            }
        }
        BinOp::Mod => {
            let yi = y as i64;
            if yi == 0 {
                0.0
            } else {
                ((x as i64) % yi) as f64
            }
        }
        BinOp::Eq => bool_f(x == y),
        BinOp::Ne => bool_f(x != y),
        BinOp::Lt => bool_f(x < y),
        BinOp::Gt => bool_f(x > y),
        BinOp::Le => bool_f(x <= y),
        BinOp::Ge => bool_f(x >= y),
        BinOp::BAnd => ((x as i64) & (y as i64)) as f64,
        BinOp::BOr => ((x as i64) | (y as i64)) as f64,
        BinOp::And => bool_f(truthy(x) && truthy(y)),
        BinOp::Or => bool_f(truthy(x) || truthy(y)),
    }
}

#[inline]
fn bool_f(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> f64 {
        let mut ctx = Context::new();
        let p = ctx.compile(src).expect("compile");
        ctx.exec(&p, &VisData::default())
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(run("1+2*3"), 7.0);
        assert_eq!(run("(1+2)*3"), 9.0);
        assert_eq!(run("10%3"), 1.0);
        assert_eq!(run("2-3-4"), -5.0);
    }

    #[test]
    fn variables_and_assignment() {
        assert_eq!(run("x=5; y=x*2; y+1"), 11.0);
        assert_eq!(run("a=10; a+=5; a"), 15.0);
        assert_eq!(run("a=10; a/=4; a"), 2.5);
    }

    #[test]
    fn builtins_if_loop_mem() {
        assert_eq!(run("if(1, 42, 99)"), 42.0);
        assert_eq!(run("if(0, 42, 99)"), 99.0);
        assert_eq!(run("s=0; i=0; loop(5, s=s+i; i=i+1); s"), 10.0);
        assert_eq!(run("megabuf(3)=7; megabuf(3)"), 7.0);
        assert_eq!(run("equal(2,2)"), 1.0);
        assert_eq!(run("above(3,2)"), 1.0);
    }

    #[test]
    fn math_library() {
        assert!((run("sqrt(16)") - 4.0).abs() < 1e-9);
        assert!((run("max(3, 7)") - 7.0).abs() < 1e-9);
        assert!((run("abs(0-5)") - 5.0).abs() < 1e-9);
        assert!((run("pow(2,10)") - 1024.0).abs() < 1e-9);
    }

    #[test]
    fn comments_are_skipped() {
        assert_eq!(run("x=1; // set x\n x=x+1; /* bump */ x"), 2.0);
    }

    #[test]
    fn shared_context_across_blocks() {
        let mut ctx = Context::new();
        let init = ctx.compile("n=100").unwrap();
        let frame = ctx.compile("n=n+1").unwrap();
        let d = VisData::default();
        ctx.exec(&init, &d);
        ctx.exec(&frame, &d);
        ctx.exec(&frame, &d);
        let n = ctx.var("n");
        assert_eq!(ctx.get(n), 102.0);
    }
}
