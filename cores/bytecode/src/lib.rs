#![doc = include_str!("../README.md")]
mod update;
pub use update::{Program, Update, has_format_of, open, seal, unseal};

macro_rules! ops { ($($n:ident),* $(,)?) => {
    #[allow(non_camel_case_types)]
    #[derive(Clone,Copy,Debug,PartialEq,Eq)]
    #[repr(u16)]
    pub enum Op { $($n),* }


    pub const OPS: &[Op] = &[$(Op::$n),*];
}}
// a = destination frame offset unless noted; `k` carries sizes or type codes.
ops!(
    Nop, Imm, Bytes, DataPtr, FnPtr, Mov1, Mov4, Mov8, Mov16, MovN, Load, Store, Lea, PtrAdd, IdxAdd, Bin, Checked, Un,
    Cast, Niche, Fill, Jmp, JmpEq, Switch, Assert, Call, CallNative, CallVirt, CallPtr, DropDyn, MakeDyn, Tls, TlsOwn,
    Intr, Ret, Trap,
    // Several steps in one. `Imm`: the second operand is a constant in the instruction, extended by its sign.
    // IdxLea is IdxAdd on an address in the frame. Over is Checked that panics itself.
    BinImm, CheckedImm, Over, OverImm, IdxLea,
    // Jump if, or panic unless, a comparison holds; see `cmp`. 4 and 8 are the size of whole numbers, F is for floats
    // and N for the other sizes.
    Jmp4, Jmp4Imm, Jmp8, Jmp8Imm, JmpF, JmpN, JmpNImm, Check4, Check4Imm, Check8, Check8Imm, CheckF, CheckN, CheckNImm,
    // Switch for the values from 0 on.
    Table,   // JmpF with a constant, which is a whole number.
    JmpFImm, // Load and JmpEq: `a` has the pointer, `k` the offset above four bits for the size.
    LoadEq,
    // Tails, see `driver/src/tail.rs`. Find and Gone skip the next instruction: Find when it succeeds, Gone when there is nothing to drop.
    TailFind, TailNew, TailPush, TailGone, TailFree,
    // Turns the tag of an enum whose variants were renumbered into the discriminant the code expects.
    TagMap, // The end of cleanup code. With k = 1, a panic that may go no further: the program ends.
    Resume
);
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Ins {
    pub op: Op,
    pub k: u16,
    pub a: u32,
    pub b: u32,
    pub c: u32,
}

pub mod ty {
    // scalar type codes
    pub const I8: u16 = 0;
    pub const I16: u16 = 1;
    pub const I32: u16 = 2;
    pub const I64: u16 = 3;
    pub const I128: u16 = 4;
    pub const U8: u16 = 5;
    pub const U16: u16 = 6;
    pub const U32: u16 = 7;
    pub const U64: u16 = 8;
    pub const U128: u16 = 9;
    pub const F32: u16 = 10;
    pub const F64: u16 = 11;
    #[inline]
    pub fn size(t: u16) -> u32 {
        [1, 2, 4, 8, 16, 1, 2, 4, 8, 16, 4, 8][t as usize]
    }
}
/// The comparison of a `Jmp4` and its relatives: `k` has the outcomes that count, and above them the type.
pub mod cmp {
    pub const LESS: u16 = 1;
    pub const EQUAL: u16 = 2;
    pub const GREATER: u16 = 4;
    /// Only with a NaN.
    pub const NEITHER: u16 = 8;
    pub const ALL: u16 = 15;
    /// The type is in the bits from here on.
    pub const TYPE: u16 = 4;
    /// Set for signed numbers.
    pub const SIGNED: u16 = 1 << 15;
}
/// Register part kinds in ABI descriptors; see `driver/src/abi.rs`.
pub mod part {
    pub const ZEXT: u32 = 0;
    pub const SEXT: u32 = 1;
    pub const FLOAT: u32 = 2;
    pub const INDIRECT: u32 = 3;
    /// Up to 8 bytes of a value that is on the stack as a whole.
    pub const STACK: u32 = 4;
}
pub mod bin {
    pub const ADD: u16 = 0;
    pub const SUB: u16 = 1;
    pub const MUL: u16 = 2;
    pub const DIV: u16 = 3;
    pub const REM: u16 = 4;
    pub const XOR: u16 = 5;
    pub const AND: u16 = 6;
    pub const OR: u16 = 7;
    pub const SHL: u16 = 8;
    pub const SHR: u16 = 9;
    pub const EQ: u16 = 10;
    pub const LT: u16 = 11;
    pub const LE: u16 = 12;
    pub const NE: u16 = 13;
    pub const GE: u16 = 14;
    pub const GT: u16 = 15;
    pub const CMP: u16 = 16;
}
macro_rules! intrinsics { ($($n:ident),* $(,)?) => {
    #[allow(non_camel_case_types)] #[repr(u16)]
    enum Number { $($n),* }
    /// The numbers of the intrinsics, for `Ins::k`.
    #[allow(non_upper_case_globals)]
    pub mod intr { $(pub const $n: u16 = super::Number::$n as u16;)* }
    /// Intrinsics executed by the VM, by number; `c` is an element size or a scalar type code.
    pub const INTRINSICS: &[&str] = &[$(stringify!($n)),*];
}}
intrinsics!(
    copy_nonoverlapping,
    copy,
    write_bytes,
    compare_bytes,
    ptr_offset_from_unsigned,
    ptr_offset_from,
    black_box,
    ctpop,
    ctlz,
    cttz,
    rotate_left,
    rotate_right,
    saturating_add,
    saturating_sub,
    raw_eq,
    typed_swap_nonoverlapping,
    abort,
    arith_offset,
    ctlz_nonzero,
    cttz_nonzero,
    bswap,
    volatile_load,
    volatile_store,
    simd_eq,
    simd_ge,
    simd_lt,
    simd_or,
    simd_and,
    simd_splat,
    simd_extract,
    simd_shr,
    simd_shl,
    simd_add,
    simd_sub,
    simd_xor,
    simd_ne,
    simd_le,
    simd_gt,
    simd_cast,
    simd_bitmask,
    simd_reduce_all,
    simd_reduce_any,
    simd_reduce_max,
    simd_reduce_min,
    simd_shuffle,
    simd_umaxp,
    atomic_load,
    atomic_store,
    atomic_xchg,
    atomic_cxchg,
    atomic_cxchgweak,
    atomic_xadd,
    atomic_xsub,
    atomic_and,
    atomic_or,
    atomic_nand,
    atomic_max,
    atomic_min,
    atomic_umax,
    atomic_umin,
    atomic_xor,
    atomic_fence,
    catch_unwind,
    max_usize,
    thread_register,
);

#[derive(Clone, Debug, PartialEq)]
pub enum Ref {
    Fn(String),
    Native(String),
    Data(String),
    Dyn(String),
    Msg(String),
    /// A function an earlier module brought, if it is still there.
    Old(String),
}
#[derive(Clone, Debug, Default)]
pub struct Func {
    pub name: String,
    pub hash: u64,
    pub frame: u32,
    pub ret: u32,
    pub args: Vec<(u32, u32)>,
    pub ins: Vec<Ins>,
    pub pool: Vec<u32>,
    pub refs: Vec<Ref>,
    /// Fields of structs with a tail that this function touches, as (struct, slot).
    pub uses: Vec<(String, u32)>,
    /// Where a panic goes, as triples in order: first instruction, end, and the cleanup code or [`NO_UNWIND`].
    pub pads: Vec<u32>,
    /// Which place in the source a check names when it fails, as pairs in order: the instruction, and the entry of `refs`
    /// that is a `Location`. With [`PASSED`] added it is the offset in the frame where the caller put a pointer to one.
    pub lines: Vec<u32>,
    /// A hash of all places in the source that the function names. `hash` leaves them out, because a function that only
    /// moved in its file is still the same.
    pub places: u64,
    /// Whether it is library code that names nothing of the app. Nor does anything it leads to, so no edit changes it.
    pub library: bool,
}
/// In `Func::pads`: a panic must not pass here.
pub const NO_UNWIND: u32 = u32::MAX;
/// In `Func::lines`: the place is the caller's.
pub const PASSED: u32 = 1 << 31;
/// Constant or static memory. Relocations hold (offset, target, addend).
#[derive(Clone, Debug, PartialEq)]
pub struct Data {
    pub name: String,
    pub align: u32,
    pub bytes: Vec<u8>,
    pub relocs: Vec<(u32, (Ref, u64))>,
}
/// The native calling convention of an interpreted function whose address is taken.
#[derive(Clone, Debug, PartialEq)]
pub struct Thunk {
    pub func: String,
    pub abi: Vec<u32>,
}
/// A concrete type viewed as a trait object.
#[derive(Clone, Debug, PartialEq)]
pub struct Dyn {
    pub name: String,
    pub trait_: String,
    pub size: u32,
    pub align: u32,
    pub drop: Option<String>,
    pub methods: Vec<Option<Ref>>,
    /// As in [`Func::library`].
    pub library: bool,
}
#[derive(Default)]
pub struct Module {
    pub funcs: Vec<Func>,
    pub datas: Vec<Data>,
    pub dyns: Vec<Dyn>,
    pub thunks: Vec<Thunk>,
    /// Fingerprints of the user crate's own types. A change means existing values cannot be used by the new code.
    pub types: Vec<(String, u64)>,
    pub tails: Vec<(String, Tail)>,
}
/// One field a struct has or had. Generation 0 is inside the struct, later ones are in a block of that number.
#[derive(Clone, Debug, PartialEq)]
pub struct TailSlot {
    pub name: String,
    pub ty: String,
    pub generation: u32,
    pub offset: u32,
    pub size: u32,
    pub align: u32,
    /// The generation that no longer has the field, or 0.
    pub removed: u32,
    pub drop: Option<String>,
    pub default: bool,
}
/// Every place a struct's fields ever had. `at` is the offset of the tail; `blocks` holds size and alignment per generation.
#[derive(Clone, Debug, PartialEq)]
pub struct Tail {
    pub size: u32,
    pub align: u32,
    pub at: u32,
    pub slots: Vec<TailSlot>,
    pub blocks: Vec<(u32, u32)>,
    /// The variants an enum ever had, in the order they first appeared. Their `body` shares the enum's tail.
    pub variants: Vec<Variant>,
}
/// `at` of an enum without a tail, which is one that is `Copy`.
pub const NO_TAIL: u32 = u32::MAX;
/// In `Func::uses`: the function tells variants of the enum apart, and knows this many.
pub const MATCHES: u32 = 1 << 31;
/// One variant. A value keeps its tag for good, whatever is added around the variant in the source.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: String,
    pub tag: u32,
    pub gone: bool,
    pub body: Tail,
}
impl Tail {
    /// Why values laid out by `old` cannot be used by code compiled for `self`.
    pub fn extends(&self, old: &Tail) -> Result<(), String> {
        let same = |a: &TailSlot, b: &TailSlot| {
            (&a.name, &a.ty, a.generation, a.offset, a.size) == (&b.name, &b.ty, b.generation, b.offset, b.size)
                && (b.removed == 0 || a.removed == b.removed)
        };
        if (self.size, self.align, self.at) != (old.size, old.align, old.at)
            || self.slots.len() < old.slots.len()
            || !self.blocks.starts_with(&old.blocks)
            || !self.slots.iter().zip(&old.slots).all(|(a, b)| same(a, b))
        {
            return Err("changed".into());
        }
        if self.variants.is_empty() != old.variants.is_empty() || self.variants.len() < old.variants.len() {
            return Err("changed".into());
        }
        for (n, o) in self.variants.iter().zip(&old.variants) {
            if (&n.name, n.tag) != (&o.name, o.tag) {
                return Err("changed".into());
            }
            if n.gone && !o.gone {
                return Err(format!("lost its variant `{}`, which a value may still be", o.name));
            }
            n.body.extends(&o.body).map_err(|e| {
                if e == "changed" {
                    e
                } else {
                    format!("{e} (variant `{}`)", n.name)
                }
            })?;
        }
        match self.slots[old.slots.len()..]
            .iter()
            .find(|s| s.removed == 0 && !s.default)
        {
            Some(s) => Err(format!("has a new field `{}`, and `{}` has no `Default`", s.name, s.ty)),
            None => Ok(()),
        }
    }
}

pub const fn fnv(mut h: u64, b: &[u8]) -> u64 {
    let mut i = 0;
    while i < b.len() {
        h = (h ^ b[i] as u64).wrapping_mul(0x100000001b3);
        i += 1
    }
    h
}
pub const FNV: u64 = 0xcbf29ce484222325;

/// Hashes names and types for lookups. Much faster than the standard hasher, which guards against hostile keys.
#[derive(Default, Clone, Copy)]
pub struct Quick(u64);
impl std::hash::Hasher for Quick {
    fn write(&mut self, b: &[u8]) {
        let (words, rest) = b.as_chunks::<8>();
        for w in words {
            self.write_u64(u64::from_le_bytes(*w))
        }
        if !rest.is_empty() {
            let mut w = [0; 8];
            w[..rest.len()].copy_from_slice(rest);
            self.write_u64(u64::from_le_bytes(w))
        }
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(x as u64)
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(x as u64)
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64)
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517cc1b727220a95)
    }
    // The table uses the top bits and the bottom ones, and multiplying only mixes upwards.
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}
pub type HashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<Quick>>;
pub type HashSet<K> = std::collections::HashSet<K, std::hash::BuildHasherDefault<Quick>>;

pub trait Ser: Sized {
    fn w(&self, o: &mut Vec<u8>);
    fn r(i: &mut &[u8]) -> Self;
}
macro_rules! num { ($($t:ty),*) => {$(impl Ser for $t { #[inline] fn w(&self,o:&mut Vec<u8>){o.extend_from_slice(&self.to_le_bytes())}
    fn r(i:&mut &[u8])->Self { let (a,b)=i.split_at(size_of::<$t>()); *i=b; <$t>::from_le_bytes(a.try_into().expect("as many bytes as asked for")) } })*} }
num!(u8, u16, u32, u64);
impl Ser for bool {
    fn w(&self, o: &mut Vec<u8>) {
        (*self as u8).w(o)
    }
    fn r(i: &mut &[u8]) -> Self {
        u8::r(i) != 0
    }
}
impl<T: Ser> Ser for Vec<T> {
    fn w(&self, o: &mut Vec<u8>) {
        (self.len() as u32).w(o);
        o.reserve(size_of_val(self.as_slice()));
        for x in self {
            x.w(o)
        }
    }
    fn r(i: &mut &[u8]) -> Self {
        (0..u32::r(i)).map(|_| T::r(i)).collect()
    }
}
impl Ser for String {
    fn w(&self, o: &mut Vec<u8>) {
        (self.len() as u32).w(o);
        o.extend_from_slice(self.as_bytes())
    }
    fn r(i: &mut &[u8]) -> Self {
        let n = u32::r(i) as usize;
        let (a, b) = i.split_at(n);
        *i = b;
        std::str::from_utf8(a).expect("names are UTF-8").to_owned()
    }
}
impl<T: Ser> Ser for Option<T> {
    fn w(&self, o: &mut Vec<u8>) {
        self.is_some().w(o);
        if let Some(x) = self {
            x.w(o)
        }
    }
    fn r(i: &mut &[u8]) -> Self {
        bool::r(i).then(|| T::r(i))
    }
}
impl<A: Ser, B: Ser> Ser for (A, B) {
    fn w(&self, o: &mut Vec<u8>) {
        self.0.w(o);
        self.1.w(o)
    }
    fn r(i: &mut &[u8]) -> Self {
        let a = A::r(i);
        (a, B::r(i))
    }
}
impl Ser for Ins {
    fn w(&self, o: &mut Vec<u8>) {
        let mut b = [0; 16];
        b[..2].copy_from_slice(&(self.op as u16).to_le_bytes());
        b[2..4].copy_from_slice(&self.k.to_le_bytes());
        b[4..8].copy_from_slice(&self.a.to_le_bytes());
        b[8..12].copy_from_slice(&self.b.to_le_bytes());
        b[12..].copy_from_slice(&self.c.to_le_bytes());
        o.extend_from_slice(&b)
    }
    fn r(i: &mut &[u8]) -> Self {
        let op = OPS[u16::r(i) as usize];
        let k = u16::r(i);
        let a = u32::r(i);
        let b = u32::r(i);
        Ins {
            op,
            k,
            a,
            b,
            c: u32::r(i),
        }
    }
}
impl Ser for Ref {
    fn w(&self, o: &mut Vec<u8>) {
        let (t, s) = match self {
            Ref::Fn(s) => (0u8, s),
            Ref::Native(s) => (1, s),
            Ref::Data(s) => (2, s),
            Ref::Dyn(s) => (3, s),
            Ref::Msg(s) => (4, s),
            Ref::Old(s) => (5, s),
        };
        t.w(o);
        s.w(o)
    }
    fn r(i: &mut &[u8]) -> Self {
        let t = u8::r(i);
        let s = String::r(i);
        match t {
            0 => Ref::Fn(s),
            1 => Ref::Native(s),
            2 => Ref::Data(s),
            3 => Ref::Dyn(s),
            4 => Ref::Msg(s),
            _ => Ref::Old(s),
        }
    }
}
macro_rules! rec { ($t:ident {$($f:ident),*}) => { impl Ser for $t { fn w(&self,o:&mut Vec<u8>){$(self.$f.w(o);)*} fn r(i:&mut &[u8])->Self{ $(let $f=Ser::r(i);)* $t{$($f),*} } } } }
rec!(Func {
    name,
    hash,
    frame,
    ret,
    args,
    ins,
    pool,
    refs,
    uses,
    pads,
    lines,
    places,
    library
});
rec!(Data {
    name,
    align,
    bytes,
    relocs
});
rec!(Dyn {
    name,
    trait_,
    size,
    align,
    drop,
    methods,
    library
});
rec!(Thunk { func, abi });
rec!(Module {
    funcs,
    datas,
    dyns,
    thunks,
    types,
    tails
});
rec!(TailSlot {
    name,
    ty,
    generation,
    offset,
    size,
    align,
    removed,
    drop,
    default
});
rec!(Tail {
    size,
    align,
    at,
    slots,
    blocks,
    variants
});
rec!(Variant { name, tag, gone, body });

/// The name of the libraries a symbol table was made for: its first line, which starts with `#`.
pub fn libraries(symbols: &str) -> &str {
    symbols.lines().next().filter(|l| l.starts_with('#')).unwrap_or("")
}
