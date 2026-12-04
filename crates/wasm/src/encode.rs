//! A small WebAssembly binary writer. Only what the code generator needs.

pub const I32: u8 = 0x7f;
pub const I64: u8 = 0x7e;

pub fn uleb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

pub fn sleb(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        let done = (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0);
        if done {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn name(out: &mut Vec<u8>, s: &str) {
    uleb(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// One function body under construction.
#[derive(Default, Clone)]
pub struct Func {
    pub params: u32,
    pub returns: bool,
    pub locals: u32,
    pub code: Vec<u8>,
}

impl Func {
    pub fn new(params: u32, returns: bool) -> Self {
        Func {
            params,
            returns,
            locals: 0,
            code: Vec::new(),
        }
    }
    /// A fresh i64 local.
    pub fn local(&mut self) -> u32 {
        let i = self.params + self.locals;
        self.locals += 1;
        i
    }
    pub fn op(&mut self, b: u8) -> &mut Self {
        self.code.push(b);
        self
    }
    pub fn i64c(&mut self, v: i64) -> &mut Self {
        self.code.push(0x42);
        sleb(&mut self.code, v);
        self
    }
    pub fn i32c(&mut self, v: i32) -> &mut Self {
        self.code.push(0x41);
        sleb(&mut self.code, v as i64);
        self
    }
    pub fn get(&mut self, l: u32) -> &mut Self {
        self.code.push(0x20);
        uleb(&mut self.code, l as u64);
        self
    }
    pub fn set(&mut self, l: u32) -> &mut Self {
        self.code.push(0x21);
        uleb(&mut self.code, l as u64);
        self
    }
    pub fn tee(&mut self, l: u32) -> &mut Self {
        self.code.push(0x22);
        uleb(&mut self.code, l as u64);
        self
    }
    pub fn gget(&mut self, g: u32) -> &mut Self {
        self.code.push(0x23);
        uleb(&mut self.code, g as u64);
        self
    }
    pub fn gset(&mut self, g: u32) -> &mut Self {
        self.code.push(0x24);
        uleb(&mut self.code, g as u64);
        self
    }
    pub fn call(&mut self, f: u32) -> &mut Self {
        self.code.push(0x10);
        uleb(&mut self.code, f as u64);
        self
    }
    /// `if` with no result.
    pub fn if_(&mut self) -> &mut Self {
        self.code.extend_from_slice(&[0x04, 0x40]);
        self
    }
    /// `if` producing an i64.
    pub fn if_i64(&mut self) -> &mut Self {
        self.code.extend_from_slice(&[0x04, I64]);
        self
    }
    pub fn else_(&mut self) -> &mut Self {
        self.code.push(0x05);
        self
    }
    pub fn end(&mut self) -> &mut Self {
        self.code.push(0x0b);
        self
    }
    pub fn block(&mut self) -> &mut Self {
        self.code.extend_from_slice(&[0x02, 0x40]);
        self
    }
    pub fn loop_(&mut self) -> &mut Self {
        self.code.extend_from_slice(&[0x03, 0x40]);
        self
    }
    pub fn br(&mut self, depth: u32) -> &mut Self {
        self.code.push(0x0c);
        uleb(&mut self.code, depth as u64);
        self
    }
    pub fn br_if(&mut self, depth: u32) -> &mut Self {
        self.code.push(0x0d);
        uleb(&mut self.code, depth as u64);
        self
    }
    pub fn ret(&mut self) -> &mut Self {
        self.code.push(0x0f);
        self
    }
    pub fn drop_(&mut self) -> &mut Self {
        self.code.push(0x1a);
        self
    }
    /// i64.load from an i64 address on the stack.
    pub fn load(&mut self, offset: u32) -> &mut Self {
        self.code.push(0xa7); // i32.wrap_i64
        self.code.push(0x29);
        uleb(&mut self.code, 3);
        uleb(&mut self.code, offset as u64);
        self
    }
    /// i64.load8_u from an i64 address on the stack.
    pub fn load8(&mut self, offset: u32) -> &mut Self {
        self.code.push(0xa7);
        self.code.push(0x31);
        uleb(&mut self.code, 0);
        uleb(&mut self.code, offset as u64);
        self
    }
    /// i64.store: stack is [i32 address, i64 value].
    pub fn store(&mut self, offset: u32) -> &mut Self {
        self.code.push(0x37);
        uleb(&mut self.code, 3);
        uleb(&mut self.code, offset as u64);
        self
    }
    /// Convert an i64 address on the stack to i32.
    pub fn addr(&mut self) -> &mut Self {
        self.code.push(0xa7);
        self
    }
    /// Turn an i64 truth value into an i32 condition.
    pub fn cond(&mut self) -> &mut Self {
        self.code.push(0xa7);
        self
    }
    /// Turn an i32 comparison result into an i64 truth value.
    pub fn widen(&mut self) -> &mut Self {
        self.code.push(0xad);
        self
    }
}

pub mod opc {
    pub const UNREACHABLE: u8 = 0x00;
    pub const I32_EQZ: u8 = 0x45;
    pub const I64_EQZ: u8 = 0x50;
    pub const I64_EQ: u8 = 0x51;
    pub const I64_NE: u8 = 0x52;
    pub const I64_LT_S: u8 = 0x53;
    pub const I64_GT_S: u8 = 0x55;
    pub const I64_LE_S: u8 = 0x57;
    pub const I64_GE_S: u8 = 0x59;
    pub const I64_ADD: u8 = 0x7c;
    pub const I64_SUB: u8 = 0x7d;
    pub const I64_MUL: u8 = 0x7e;
    pub const I64_DIV_S: u8 = 0x7f;
    pub const I64_REM_S: u8 = 0x81;
    pub const I64_XOR: u8 = 0x85;
    pub const I64_SHR_U: u8 = 0x88;
    pub const MEMORY_SIZE: u8 = 0x3f;
    pub const MEMORY_GROW: u8 = 0x40;
    pub const I64_EXTEND_I32_U: u8 = 0xad;
    pub const I32_WRAP_I64: u8 = 0xa7;
}

pub struct Import {
    pub module: String,
    pub name: String,
    pub params: u32,
    pub returns: bool,
}

#[derive(Default)]
pub struct ModuleBuilder {
    pub imports: Vec<Import>,
    pub funcs: Vec<Func>,
    pub exports: Vec<(String, u32)>,
    /// Mutable i64 globals with their initial values.
    pub globals: Vec<i64>,
    pub data: Vec<(u32, Vec<u8>)>,
    pub min_pages: u32,
}

impl ModuleBuilder {
    pub fn finish(&self) -> Vec<u8> {
        let mut out = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
        // Types: dedupe (params, returns).
        let mut sigs: Vec<(u32, bool)> = Vec::new();
        let sig_of = |p: u32, r: bool, sigs: &mut Vec<(u32, bool)>| -> u32 {
            match sigs.iter().position(|s| *s == (p, r)) {
                Some(i) => i as u32,
                None => {
                    sigs.push((p, r));
                    (sigs.len() - 1) as u32
                }
            }
        };
        let import_sigs: Vec<u32> = self.imports.iter().map(|i| sig_of(i.params, i.returns, &mut sigs)).collect();
        let func_sigs: Vec<u32> = self.funcs.iter().map(|f| sig_of(f.params, f.returns, &mut sigs)).collect();

        let mut sec = Vec::new();
        uleb(&mut sec, sigs.len() as u64);
        for (p, r) in &sigs {
            sec.push(0x60);
            uleb(&mut sec, *p as u64);
            sec.extend(std::iter::repeat_n(I64, *p as usize));
            if *r {
                sec.extend_from_slice(&[1, I64]);
            } else {
                sec.push(0);
            }
        }
        section(&mut out, 1, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, self.imports.len() as u64);
        for (imp, s) in self.imports.iter().zip(&import_sigs) {
            name(&mut sec, &imp.module);
            name(&mut sec, &imp.name);
            sec.push(0x00);
            uleb(&mut sec, *s as u64);
        }
        section(&mut out, 2, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, self.funcs.len() as u64);
        for s in &func_sigs {
            uleb(&mut sec, *s as u64);
        }
        section(&mut out, 3, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, 1);
        sec.push(0x00);
        uleb(&mut sec, self.min_pages.max(1) as u64);
        section(&mut out, 5, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, self.globals.len() as u64);
        for g in &self.globals {
            sec.extend_from_slice(&[I64, 0x01, 0x42]);
            sleb(&mut sec, *g);
            sec.push(0x0b);
        }
        section(&mut out, 6, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, (self.exports.len() + 1) as u64);
        name(&mut sec, "memory");
        sec.push(0x02);
        uleb(&mut sec, 0);
        for (n, f) in &self.exports {
            name(&mut sec, n);
            sec.push(0x00);
            uleb(&mut sec, *f as u64);
        }
        section(&mut out, 7, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, self.funcs.len() as u64);
        for f in &self.funcs {
            let mut body = Vec::new();
            if f.locals > 0 {
                uleb(&mut body, 1);
                uleb(&mut body, f.locals as u64);
                body.push(I64);
            } else {
                uleb(&mut body, 0);
            }
            body.extend_from_slice(&f.code);
            body.push(0x0b);
            uleb(&mut sec, body.len() as u64);
            sec.extend(body);
        }
        section(&mut out, 10, &sec);

        let mut sec = Vec::new();
        uleb(&mut sec, self.data.len() as u64);
        for (off, bytes) in &self.data {
            sec.push(0x00);
            sec.push(0x41);
            sleb(&mut sec, *off as i64);
            sec.push(0x0b);
            uleb(&mut sec, bytes.len() as u64);
            sec.extend_from_slice(bytes);
        }
        section(&mut out, 11, &sec);
        out
    }
}

fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    uleb(out, body.len() as u64);
    out.extend_from_slice(body);
}
