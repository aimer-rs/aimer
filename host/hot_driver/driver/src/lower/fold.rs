//! Works out operations on constants. Library code is full of them once its types are known: the size of an element
//! compared with zero, an alignment less one, a step of 1 converted to the type of the range.
use super::{Code, code, fuse, sc, tidy};
use rustc_public::{
    mir::*,
    ty::{Allocation, ConstantKind, MirConst, Ty},
};

/// A constant of a type for whole numbers.
#[derive(Clone, Copy)]
struct Number {
    /// Zeros above the size of the type.
    bits: u64,
    size: u32,
    signed: bool,
}
impl Number {
    fn of(o: &Operand, c: &Code) -> Option<Number> {
        Number::new(fuse::bits(o)?, o.ty(&c.locals).ok()?)
    }
    /// The low bits of `v`. `None` for a type that is no whole number of at most 64 bits.
    fn new(v: u64, t: Ty) -> Option<Number> {
        let c = code(t).ok()?;
        let size = sc::size(c) * 8;
        (size <= 64 && !matches!(c, sc::F32 | sc::F64)).then(|| Number {
            bits: v & (u64::MAX >> (64 - size)),
            size,
            signed: c < sc::U8,
        })
    }
    /// The number itself, whatever its type.
    fn value(self) -> i128 {
        if self.signed {
            ((self.bits << (64 - self.size)) as i64 >> (64 - self.size)) as i128
        } else {
            self.bits as i128
        }
    }
}
fn binary(op: BinOp, x: Number, y: Number) -> Option<u64> {
    let (a, b) = (x.value(), y.value());
    Some(match op {
        BinOp::Add | BinOp::AddUnchecked => (a + b) as u64,
        BinOp::Sub | BinOp::SubUnchecked => (a - b) as u64,
        BinOp::Mul | BinOp::MulUnchecked => a.wrapping_mul(b) as u64,
        BinOp::BitAnd => x.bits & y.bits,
        BinOp::BitOr => x.bits | y.bits,
        BinOp::BitXor => x.bits ^ y.bits,
        BinOp::Shl | BinOp::ShlUnchecked if (0..x.size as i128).contains(&b) => x.bits << b,
        BinOp::Shr | BinOp::ShrUnchecked if (0..x.size as i128).contains(&b) => (a >> b) as u64,
        BinOp::Eq => (a == b) as u64,
        BinOp::Ne => (a != b) as u64,
        BinOp::Lt => (a < b) as u64,
        BinOp::Le => (a <= b) as u64,
        BinOp::Gt => (a > b) as u64,
        BinOp::Ge => (a >= b) as u64,
        _ => return None,
    })
}
/// `x == false` and the like, which is `x` or its opposite.
fn same_or_not(r: &Rvalue, c: &Code) -> Option<Rvalue> {
    let Rvalue::BinaryOp(op @ (BinOp::Eq | BinOp::Ne), a, b) = r else {
        return None;
    };
    if !a.ty(&c.locals).ok()?.kind().is_bool() {
        return None;
    }
    let (known, other) = [(a, b), (b, a)].into_iter().find_map(|(k, o)| Some((fuse::bits(k)?, o)))?;
    Some(if (known == 1) == (*op == BinOp::Eq) {
        Rvalue::Use(other.clone(), WithRetag::No)
    } else {
        Rvalue::UnaryOp(UnOp::Not, other.clone())
    })
}
/// `x & true` and the like: the operand that is the result.
fn neutral<'a>(op: BinOp, a: &'a Operand, b: &'a Operand, c: &Code) -> Option<&'a Operand> {
    if !a.ty(&c.locals).ok()?.kind().is_bool() {
        return None;
    }
    [(a, b), (b, a)].into_iter().find_map(|(known, other)| match (op, fuse::bits(known)?) {
        (BinOp::BitAnd, 1) | (BinOp::BitOr, 0) => Some(other),
        (BinOp::BitAnd, 0) | (BinOp::BitOr, 1) => Some(known),
        _ => None,
    })
}
/// A constant of type `t`. Only its bytes and its type are ever looked at, so the rest is that of `like`.
fn constant(like: &Operand, bits: u64, t: Ty) -> Option<Operand> {
    let Operand::Constant(c) = like else { return None };
    let n = Number::new(bits, t)?;
    let ConstantKind::Allocated(a) = c.const_.kind() else {
        return None;
    };
    let bytes = n.bits.to_le_bytes()[..n.size as usize / 8].iter().map(|b| Some(*b)).collect();
    let kind = ConstantKind::Allocated(Allocation { bytes, ..a.clone() });
    Some(Operand::Constant(ConstOperand {
        const_: MirConst::new(kind, t, c.const_.id),
        ..c.clone()
    }))
}
fn result(r: &Rvalue, t: Ty, c: &Code) -> Option<Operand> {
    match r {
        Rvalue::BinaryOp(op, a, b) => {
            if let Some(o) = neutral(*op, a, b, c) {
                return Some(o.clone());
            }
            constant(a, binary(*op, Number::of(a, c)?, Number::of(b, c)?)?, t)
        }
        Rvalue::Cast(CastKind::IntToInt, o, _) => constant(o, Number::of(o, c)?.value() as u64, t),
        Rvalue::UnaryOp(UnOp::Not, o) => {
            let n = Number::of(o, c)?;
            constant(o, if t.kind().is_bool() { n.bits ^ 1 } else { !n.bits }, t)
        }
        _ => None,
    }
}
/// Returns whether it changed anything.
pub fn constants(c: &mut Code) -> bool {
    let mut found = false;
    let mut blocks = std::mem::take(&mut c.blocks);
    let of_index = |b: &BasicBlock| match &b.terminator.kind {
        TerminatorKind::Assert { cond, msg: AssertMessage::BoundsCheck { .. }, .. } => tidy::whole(cond),
        _ => None,
    };
    for (s, index) in blocks.iter_mut().flat_map(|b| {
        let index = of_index(b);
        b.statements.iter_mut().map(move |s| (s, index))
    }) {
        if let StatementKind::Assign(p, r) = &mut s.kind
            && p.projection.is_empty()
            && let Some(o) = result(r, c.locals[p.local].ty, c)
        {
            // The message of a check that is known to fail needs the numbers that were compared.
            if index == Some(p.local) && fuse::bits(&o) == Some(0) {
                continue;
            }
            *r = Rvalue::Use(o, WithRetag::No);
            found = true
        } else if let StatementKind::Assign(_, r) = &mut s.kind
            && let Some(new) = same_or_not(r, c)
        {
            *r = new;
            found = true
        }
    }
    c.blocks = blocks;
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(v: i64, size: u32, signed: bool) -> Number {
        let bits = v as u64 & (u64::MAX >> (64 - size));
        Number { bits, size, signed }
    }

    #[test]
    fn numbers_keep_their_sign() {
        assert_eq!(n(-1, 8, true).value(), -1);
        assert_eq!(n(-1, 8, false).value(), 255);
        assert_eq!(n(-1, 64, false).value(), u64::MAX as i128);
        assert_eq!(n(i64::MIN, 64, true).value(), i64::MIN as i128);
    }

    #[test]
    fn operations_depend_on_the_type() {
        assert_eq!(binary(BinOp::Lt, n(-1, 32, true), n(0, 32, true)), Some(1));
        assert_eq!(binary(BinOp::Lt, n(-1, 32, false), n(0, 32, false)), Some(0));
        assert_eq!(binary(BinOp::Shr, n(-8, 32, true), n(1, 32, false)), Some(-4i64 as u64));
        assert_eq!(binary(BinOp::Shr, n(-8, 32, false), n(1, 32, false)), Some(0x7fff_fffc));
        assert_eq!(binary(BinOp::Shl, n(1, 32, false), n(32, 32, false)), None);
        assert_eq!(binary(BinOp::Div, n(1, 32, false), n(0, 32, false)), None);
    }
}
