//! Operations the VM does in one step although MIR spells them out: a comparison with the jump or the check that
//! follows it, arithmetic with its overflow check, and either with a constant.
use super::*;

/// A statement that is lowered with the terminator of its block.
pub(super) struct Fused {
    pub statement: usize,
    op: BinOp,
    a: Operand,
    b: Operand,
    /// The pair of result and flag, for a checked operation.
    pair: Option<usize>,
}
/// The VM's number of an operator.
pub(super) fn number(op: BinOp) -> u16 {
    match op {
        BinOp::Add | BinOp::AddUnchecked => bin::ADD,
        BinOp::Sub | BinOp::SubUnchecked => bin::SUB,
        BinOp::Mul | BinOp::MulUnchecked => bin::MUL,
        BinOp::Div => bin::DIV,
        BinOp::Rem => bin::REM,
        BinOp::BitXor => bin::XOR,
        BinOp::BitAnd => bin::AND,
        BinOp::BitOr => bin::OR,
        BinOp::Shl | BinOp::ShlUnchecked => bin::SHL,
        BinOp::Shr | BinOp::ShrUnchecked => bin::SHR,
        BinOp::Eq => bin::EQ,
        BinOp::Lt => bin::LT,
        BinOp::Le => bin::LE,
        BinOp::Ne => bin::NE,
        BinOp::Ge => bin::GE,
        BinOp::Gt => bin::GT,
        BinOp::Cmp => bin::CMP,
        BinOp::Offset => unreachable!("lowered as an index"),
    }
}
/// The outcomes of a comparison for which an operator, given as its number, says yes.
fn outcomes(op: u16) -> Option<u16> {
    use cmp::*;
    Some(match op {
        bin::EQ => EQUAL,
        bin::NE => ALL - EQUAL,
        bin::LT => LESS,
        bin::LE => LESS | EQUAL,
        bin::GT => GREATER,
        bin::GE => GREATER | EQUAL,
        _ => return None,
    })
}
/// Whether an instruction jumps for some outcomes of a comparison.
pub(super) fn jumps(op: Op) -> bool {
    use Op::*;
    matches!(op, Jmp4 | Jmp4Imm | Jmp8 | Jmp8Imm | JmpF | JmpFImm | JmpN | JmpNImm | LoadEq)
}
/// The operator that gives the same result with its operands the other way round.
fn mirrored(op: BinOp) -> Option<BinOp> {
    use BinOp::*;
    Some(match op {
        Add | AddUnchecked | Mul | MulUnchecked | BitXor | BitAnd | BitOr | Eq | Ne => op,
        Lt => Gt,
        Gt => Lt,
        Le => Ge,
        Ge => Le,
        _ => return None,
    })
}
/// The bits of a constant that is a plain number.
pub(super) fn bits(o: &Operand) -> Option<u64> {
    match o {
        Operand::RuntimeChecks(k) => Some(matches!(k, RuntimeChecks::OverflowChecks) as u64),
        Operand::Constant(c) => {
            let ConstantKind::Allocated(a) = c.const_.kind() else {
                return None;
            };
            if !a.provenance.ptrs.is_empty() || a.bytes.is_empty() || a.bytes.len() > 8 {
                return None;
            }
            let mut w = [0; 8];
            for (to, from) in w.iter_mut().zip(&a.bytes) {
                *to = (*from)?
            }
            Some(u64::from_le_bytes(w))
        }
        _ => None,
    }
}
/// The constant of type `c` in 32 bits, when extending them by their sign gives it back.
fn short(o: &Operand, c: u16) -> Option<u32> {
    if matches!(c, sc::F32 | sc::F64) {
        return None;
    }
    small(bits(o)?, c)
}
/// The value of type `c` with these bits as the constant of an instruction, if it can be one: extended by its sign, or
/// converted for a float, it has to give the same bits.
pub(super) fn small(v: u64, c: u16) -> Option<u32> {
    match c {
        sc::I128 | sc::U128 => None,
        sc::F32 => {
            let n = f32::from_bits(v as u32) as i32;
            ((n as f32).to_bits() == v as u32).then_some(n as u32)
        }
        sc::F64 => {
            let n = f64::from_bits(v) as i32;
            ((n as f64).to_bits() == v).then_some(n as u32)
        }
        _ => {
            let unused = 64 - sc::size(c) * 8;
            ((v as u32 as i32 as u64) << unused == v << unused).then_some(v as u32)
        }
    }
}

impl L<'_> {
    /// Operator and type, where the first operand is, and the second one, when that is a small constant.
    pub(super) fn with_constant(&mut self, op: BinOp, a: &Operand, b: &Operand) -> R<Option<(u16, u32, u32)>> {
        let t = self.oty(a)?;
        // The second operand of a shift can have another type, and so can the one of an offset.
        if matches!(op, BinOp::Offset | BinOp::Cmp) || t != self.oty(b)? {
            return Ok(None);
        }
        let Ok(c) = code(t) else { return Ok(None) };
        let (op, x, y) = match (short(b, c), short(a, c), mirrored(op)) {
            (Some(y), _, _) => (op, a, y),
            (_, Some(x), Some(m)) => (m, b, x),
            _ => return Ok(None),
        };
        Ok(Some(((number(op) << 8) | c, self.operand(x)?.0, y)))
    }
    /// Operator and type, the operands, and whether the second one is a constant.
    fn operands(&mut self, f: &Fused) -> R<(u16, u32, u32, bool)> {
        if let Some((k, x, y)) = self.with_constant(f.op, &f.a, &f.b)? {
            return Ok((k, x, y, true));
        }
        let ((x, t), (y, _)) = (self.operand(&f.a)?, self.operand(&f.b)?);
        Ok(((number(f.op) << 8) | code(t)?, x, y, false))
    }
    /// Emits the comparison of `f`. It jumps to `c` if the outcome is `wanted`, or panics with message `c` unless it is.
    fn compare(&mut self, f: &Fused, wanted: bool, jump: bool, c: u32) -> R<()> {
        use Op::*;
        let (k, x, y, constant) = self.operands(f)?;
        let (op, t) = (k >> 8, k & 255);
        let yes = outcomes(op).ok_or("no comparison")?;
        let ways = if wanted { yes } else { cmp::ALL - yes };
        let signed = if t <= sc::I128 { cmp::SIGNED } else { 0 };
        let ops = match (t, sc::size(t)) {
            (sc::F32 | sc::F64, _) => [JmpF, JmpF, CheckF, CheckF],
            (_, 4) => [Jmp4, Jmp4Imm, Check4, Check4Imm],
            (_, 8) => [Jmp8, Jmp8Imm, Check8, Check8Imm],
            _ => [JmpN, JmpNImm, CheckN, CheckNImm],
        };
        let op = ops[constant as usize + if jump { 0 } else { 2 }];
        self.e(op, ways | t << cmp::TYPE | signed, x, y, c);
        Ok(())
    }
    /// The last statement of a block, if it can become one operation with the terminator.
    pub(super) fn fused(&self, b: &BasicBlock) -> Option<Fused> {
        let uses = &self.tidy.uses;
        if let Some((statement, l)) = tidy::checked(b, uses)
            && let Some((_, _, Rvalue::CheckedBinaryOp(op, a, y))) = tidy::last(b)
        {
            return Some(Fused {
                statement,
                op: *op,
                a: a.clone(),
                b: y.clone(),
                pair: Some(l),
            });
        }
        let on = match &b.terminator.kind {
            TerminatorKind::SwitchInt { discr, .. } => discr,
            TerminatorKind::Assert { cond, .. } => cond,
            _ => return None,
        };
        let (statement, p, Rvalue::BinaryOp(op, a, y)) = tidy::last(b)? else {
            return None;
        };
        let small = |o: &Operand| self.oty(o).and_then(code).is_ok_and(|c| sc::size(c) <= 8);
        (*op != BinOp::Offset
            && outcomes(number(*op)).is_some()
            && tidy::whole(on) == Some(p.local) && uses[p.local].once() && small(a)).then(|| Fused {
            statement,
            op: *op,
            a: a.clone(),
            b: y.clone(),
            pair: None,
        })
    }
    /// Lowers the assertion that ends block `b`, together with what it is about.
    pub(super) fn fused_assert(&mut self, f: &Fused, b: usize, expected: bool, text: &str) -> R<()> {
        // The VM fills in the two numbers it compared.
        let text = match text {
            "index out of bounds" => "index out of bounds: the len is {len} but the index is {index}",
            t => t,
        };
        if let Some(l) = f.pair {
            // The message follows from the operator.
            let out = self.off[self.tidy.results.get(&b).copied().unwrap_or(l)];
            let (k, x, y, constant) = self.operands(f)?;
            self.e(if constant { Op::OverImm } else { Op::Over }, k, out, x, y);
            return Ok(());
        }
        let m = self.rf(Ref::Msg(text.into()));
        self.compare(f, expected, false, m)
    }
    /// Lowers a branch. Returns the block that comes next when no jump is taken, if that can happen.
    pub(super) fn switch(
        &mut self,
        discr: &Operand,
        targets: &SwitchTargets,
        fused: Option<&Fused>,
        blocks: &[BasicBlock],
        todo: &mut Vec<usize>,
    ) -> R<Option<usize>> {
        if let Some(v) = bits(discr) {
            let taken = targets.branches().find(|b| b.0 == v as u128);
            return Ok(Some(taken.map_or(targets.otherwise(), |b| b.1)));
        }
        let mut br: Vec<_> = targets.branches().collect();
        let mut rest = targets.otherwise();
        // rustc says so when the values above are all there are.
        if br.len() > 1
            && matches!(blocks[rest].terminator.kind, TerminatorKind::Unreachable)
            && blocks[rest].statements.is_empty()
        {
            rest = br.pop().expect("more than one").1
        }
        if let Some(f) = fused {
            let [(v, to)] = br[..] else {
                return Err("a truth value with more than two branches".into());
            };
            self.compare(f, v != 0, true, 0)?;
            self.pjumps.push((usize::MAX - (self.ins.len() - 1), to));
            todo.push(to);
            return Ok(Some(rest));
        }
        let (x, t) = self.operand(discr)?;
        let n = sc::size(code(t)?) as u16;
        if br.len() == 1 && br[0].0 <= u32::MAX as u128 && n <= 8 {
            self.pjumps.push((usize::MAX - self.ins.len(), br[0].1));
            self.e(Op::JmpEq, n, x, br[0].0 as u32, 0);
            todo.push(br[0].1);
            return Ok(Some(rest));
        }
        // The list below has room for 64 bits, so larger values are compared one by one before it.
        for (v, to) in br.extract_if(.., |b| b.0 > u64::MAX as u128) {
            let (known, same) = (self.tmp(16, 16), self.tmp(1, 1));
            self.imm(known, v as u64, 8);
            self.imm(known + 8, (v >> 64) as u64, 8);
            self.e(Op::Bin, bin::EQ << 8 | sc::U128, same, x, known);
            self.pjumps.push((usize::MAX - self.ins.len(), to));
            self.e(Op::JmpEq, 1, same, 1, 0);
            todo.push(to)
        }
        if br.is_empty() {
            return Ok(Some(rest));
        }
        let p = self.pool.len();
        // Without gaps the value is the place in the table.
        let table = n <= 8 && br.iter().enumerate().all(|(i, b)| b.0 == i as u128);
        for (v, b) in &br {
            if !table {
                self.pool.extend([*v as u32, (*v >> 32) as u32])
            }
            self.pjumps.push((self.pool.len(), *b));
            self.pool.push(0);
            todo.push(*b)
        }
        self.pjumps.push((self.pool.len(), rest));
        self.pool.push(0);
        todo.push(rest);
        let op = if table { Op::Table } else { Op::Switch };
        self.e(op, n, x, p as u32, br.len() as u32);
        Ok(None)
    }
}
