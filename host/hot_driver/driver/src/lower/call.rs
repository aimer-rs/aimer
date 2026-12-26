//! Calls: functions, intrinsics, drops and inline assembly.
use super::*;

impl L<'_> {
    pub(super) fn intrinsic(
        &mut self,
        i: Instance,
        args: &[Operand],
        out: u32,
        rt: Ty,
        term: &Terminator,
    ) -> R<()> {
        let n = i.intrinsic_name().unwrap();
        let targ = i.args().0.iter().find_map(|a| match a {
            GenericArgKind::Type(t) => Some(*t),
            _ => None,
        });
        match n.as_str() {
            "assert_inhabited"
            | "assert_zero_valid"
            | "assert_mem_uninitialized_valid"
            | "cold_path"
            | "assume" => return Ok(()),
            "likely" | "unlikely" => {
                let (x, _) = self.operand(&args[0])?;
                self.mov(out, x, 1);
                return Ok(());
            }
            "is_val_statically_known" => {
                self.imm(out, 0, 1);
                return Ok(());
            }
            "abort_immediate" => return Err("abort".into()),
            "size_of" | "align_of" | "min_align_of" | "needs_drop" | "type_id" | "type_name" => {
                let a = i.try_const_eval(rt).map_err(|e| format!("{e:?}"))?;
                return self.alloc_into(&a, out, rt);
            }
            "size_of_val" | "align_of_val" | "min_align_of_val" => {
                let (x, _) = self.operand(&args[0])?;
                let (n, al) = self.measure(targ.unwrap(), x + 8)?;
                self.mov(
                    out,
                    if i.intrinsic_name().unwrap().starts_with("size") {
                        n
                    } else {
                        al
                    },
                    8,
                );
                return Ok(());
            }
            "exact_div" => return self.binary(BinOp::Div, &args[0], &args[1], out),
            "caller_location" => {
                let p = self.caller(term)?;
                self.mov(out, p, 8);
                return Ok(());
            }
            _ => {}
        }
        let Some(id) = INTRINSICS.iter().position(|x| *x == n) else {
            if i.has_body() {
                return Err(format!("intrinsic {n} (has fallback)"));
            }
            return Err(format!("intrinsic {n}"));
        };
        let t = targ.unwrap_or(Ty::bool_ty());
        let aux = if n.starts_with("simd_") {
            (simd_lane(t)? as u32) << 16 | size(t)?
        } else if matches!(
            n.as_str(),
            "ctpop"
                | "ctlz"
                | "cttz"
                | "ctlz_nonzero"
                | "cttz_nonzero"
                | "bswap"
                | "rotate_left"
                | "rotate_right"
                | "saturating_add"
                | "saturating_sub"
        ) {
            code(t)? as u32
        } else {
            size(t)?
        };
        let xs = args
            .iter()
            .map(|a| self.operand(a).map(|x| x.0))
            .collect::<R<Vec<_>>>()?;
        let p = self.pool.len() as u32;
        self.pool.extend(xs);
        if n.starts_with("simd_") {
            self.pool.push(if n == "simd_shuffle" {
                size(rt)? / sc::size(simd_lane(rt)?)
            } else {
                match simd_lane(rt) {
                    Ok(c) => c as u32,
                    Err(_) => size(rt)?,
                }
            })
        } // result lanes, or the size of a scalar result
        self.e(Op::Intr, id as u16, out, p, aux);
        Ok(())
    }
    pub(super) fn args(&mut self, xs: &[u32], abi: &[u32]) -> u32 {
        let p = self.pool.len() as u32;
        self.pool.extend(xs);
        self.pool.extend(abi);
        p
    }
    pub(super) fn call(
        &mut self,
        func: &Operand,
        args: &[Operand],
        dest: &Place,
        term: &Terminator,
    ) -> R<()> {
        let ft = self.oty(func)?;
        let (dst, rt) = self.place(dest)?;
        let s = shape(rt)?;
        let n = s.size.bytes() as u32;
        let out = match dst.b {
            Base::Frame(o) => o,
            _ => self.tmp(n, s.abi_align as u32),
        };
        let sig = ft.kind().fn_sig().ok_or("callee signature")?.skip_binder();
        let target = match rigid(ft)? {
            RigidTy::FnDef(d, a) => Some(Instance::resolve(d, &a).map_err(|e| format!("{e:?}"))?),
            _ => None,
        };
        if let Some(i) = target {
            if i.is_empty_shim() {
                return Ok(());
            }
            // A hint to the processor while spinning.
            if i.is_foreign_item() && matches!(&*i.mangled_name(), "llvm.aarch64.isb" | "llvm.x86.sse2.pause") {
                return Ok(());
            }
            if i.is_foreign_item() && i.mangled_name() == "llvm.aarch64.neon.umaxp.v16i8" {
                let mut p = vec![];
                for a in args {
                    p.push(self.operand(a)?.0)
                }
                let out = self.tmp(16, 16);
                let at = self.pool.len() as u32;
                self.pool.extend(p);
                self.e(
                    Op::Intr,
                    intr::simd_umaxp,
                    out,
                    at,
                    (sc::U8 as u32) << 16 | 16,
                );
                return self.write(dst, out, 16);
            }
            if let Some(v) = constructor(i) {
                if let Some((_, w)) = tail::of(rt) {
                    return self.build_adt(dst, w, rt, v, args);
                }
                let s = shape(rt)?;
                for (j, a) in args.iter().enumerate() {
                    let d = field_off(&s, Some(v), j)?;
                    self.operand_to(a, dst.at(d))?
                }
                return self.set_variant(dst, rt, v);
            }
            if i.kind == InstanceKind::Intrinsic
                && !(i.body().is_some()
                    && !INTRINSICS.contains(&i.intrinsic_name().unwrap().as_str())
                    && !HANDLED.contains(&i.intrinsic_name().unwrap().as_str()))
            {
                self.intrinsic(i, args, out, rt, term)?;
                return self.write(dst, out, n);
            }
        }
        let mut xs = vec![];
        let mut ns = vec![];
        for (i, a) in args.iter().enumerate() {
            // `FnOnce::call_once` on a `dyn` receiver passes the value in place.
            if let Operand::Move(p) = a
                && i == 0
                && matches!(
                    target,
                    Some(Instance {
                        kind: InstanceKind::Virtual { .. },
                        ..
                    })
                )
            {
                let (l, t) = self.place(p)?;
                if is_unsized(t) {
                    let x = self.tmp(16, 8);
                    self.addr(l, x);
                    let m = l.meta.ok_or("missing vtable")?;
                    self.mov(x + 8, m, 8);
                    xs.push(x);
                    ns.push(16);
                    continue;
                }
            }
            let (x, t) = self.operand(a)?;
            if sig.abi == Abi::RustCall && i + 1 == args.len() {
                let s = shape(t)?;
                if let RigidTy::Tuple(ts) = rigid(t)? {
                    for (j, t) in ts.iter().enumerate() {
                        xs.push(x + field_off(&s, None, j)?);
                        ns.push(size(*t)?)
                    }
                }
            } else {
                xs.push(x);
                ns.push(size(t)?)
            }
        }
        // The place of the call is a hidden last argument.
        if target.is_some_and(|i| i.requires_caller_location()) {
            xs.push(self.caller(term)?);
            ns.push(8)
        }
        let k = xs.len() as u16;
        match target {
            None => {
                let (f, _) = self.operand(func)?;
                let RigidTy::FnPtr(sig) = rigid(ft)? else {
                    return Err("callee type".into());
                };
                let full = sig.fn_ptr_abi().map_err(|e| format!("{e:?}"))?;
                self.own_arguments(&full, args, &mut xs, &ns);
                let abi = crate::abi::describe(&full)?;
                let p = self.args(&xs, &abi);
                self.e(Op::CallPtr, k, f, p, out)
            }
            Some(i) => {
                if let InstanceKind::Virtual { idx } = i.kind {
                    let full = i.fn_abi().map_err(|e| format!("{e:?}"))?;
                    self.own_arguments(&full, args, &mut xs, &ns);
                    let abi = crate::abi::describe(&full)?;
                    let p = self.args(&xs, &abi);
                    self.e(Op::CallVirt, k, idx as u32, p, out)
                } else {
                    match self.g.callee(i)? {
                        Ref::Native(m) => {
                            let full = i.fn_abi().map_err(|e| format!("{e:?}"))?;
                            if full.args.len() != xs.len() {
                                return Err(format!("argument count for `{m}`"));
                            }
                            self.own_arguments(&full, args, &mut xs, &ns);
                            let abi = match self.g.native_abi.get(&m) {
                                Some(a) => a.clone(),
                                None => {
                                    let a = crate::abi::describe(&full)
                                        .map_err(|e| format!("{e}: `{}`", i.name()))?;
                                    self.g.native_abi.insert(m.clone(), a.clone());
                                    a
                                }
                            };
                            let p = self.args(&xs, &abi);
                            let r = self.rf(Ref::Native(m));
                            self.e(Op::CallNative, xs.len() as u16, r, p, out)
                        }
                        r => {
                            let p = self.args(&xs, &[]);
                            let r = self.rf(r);
                            self.e(Op::Call, k, r, p, out)
                        }
                    }
                }
            }
        }
        self.write(dst, out, n)
    }
    /// A pointer to what a function that is called here is told about its caller.
    fn caller(&mut self, term: &Terminator) -> R<u32> {
        match self.code.caller_location(self.here, term) {
            None => self.passed.ok_or_else(|| "a caller that nobody passed".into()),
            Some(c) => {
                let first = self.refs.len();
                let o = self.t8();
                self.constant(&c, o)?;
                self.places.extend(first as u32..self.refs.len() as u32);
                Ok(o)
            }
        }
    }
    /// Notes which place the check that was just written names.
    pub(super) fn checks(&mut self, term: &Terminator) -> R<()> {
        let to = match self.code.caller_location(self.here, term) {
            None => self.passed.ok_or("a caller that nobody passed")? | PASSED,
            Some(c) => {
                // Writes the constant to learn its name, and takes the instruction back.
                let (first, n) = (self.refs.len(), self.ins.len());
                let o = self.t8();
                self.constant(&c, o)?;
                self.places.extend(first as u32..self.refs.len() as u32);
                let [Ins { op: Op::DataPtr, b, c: 0, .. }] = self.ins[n..] else {
                    return Err("a place in the source that is no constant".into());
                };
                self.ins.truncate(n);
                b
            }
        };
        self.lines.extend([self.ins.len() as u32 - 1, to]);
        Ok(())
    }
    /// Compiled code is given the address of a large argument and may change it. So what is only a copy, or shares its
    /// place with something else, gets a place of its own.
    fn own_arguments(&mut self, full: &FnAbi, args: &[Operand], xs: &mut [u32], ns: &[u32]) {
        for j in 0..xs.len().min(full.args.len()) {
            // The last one may be a tuple that is passed in pieces.
            let Some(o) = args.get(j).or(args.last()) else { return };
            let keep = match o {
                Operand::Copy(_) => true,
                Operand::Move(p) => {
                    self.shared.contains_key(&p.local) || self.shared.values().any(|s| s.0 == p.local)
                }
                _ => false,
            };
            if keep && crate::abi::is_indirect(full, j) {
                let o = self.tmp(ns[j], 16);
                self.mov(o, xs[j], ns[j]);
                xs[j] = o
            }
        }
    }
    pub(super) fn drop(&mut self, p: &Place) -> R<()> {
        let (l, t, added) = self.place_with(p, true)?;
        let i = Instance::resolve_drop_in_place(t);
        if i.is_empty_shim() {
            return Ok(());
        }
        // A field the value never got needs no drop.
        let skip = if let (true, Base::Ptr(b, _)) = (added, l.b) {
            self.e(Op::JmpEq, 8, b, 0, 0);
            Some(self.ins.len() - 1)
        } else {
            None
        };
        self.drop_at(l, t, i)?;
        if let Some(j) = skip {
            self.ins[j].c = self.ins.len() as u32
        }
        Ok(())
    }
    pub(super) fn drop_at(&mut self, l: Loc, t: Ty, i: Instance) -> R<()> {
        let x = self.tmp(16, 8);
        self.addr(l, x);
        if let Some(m) = l.meta {
            self.mov(x + 8, m, 8)
        }
        if matches!(rigid(t)?, RigidTy::Dynamic(..)) {
            self.e(Op::DropDyn, 0, x, 0, 0);
            return Ok(());
        }
        let r = self.g.callee(i)?;
        if let Ref::Native(_) = r {
            return Err("native drop glue".into());
        }
        let r = self.rf(r);
        let p = self.args(&[x], &[]);
        let o = self.t8();
        self.e(Op::Call, 1, r, p, o);
        Ok(())
    }
    /// Assembly cannot be interpreted, so only blocks with a known meaning are accepted.
    pub(super) fn assembly(&mut self, template: &str, operands: &[InlineAsmOperand]) -> R<()> {
        let text: String = template
            .chars()
            .filter(|c| !matches!(c, '"' | '\\' | ' ' | '`'))
            .collect();
        let out = operands
            .iter()
            .find_map(|o| o.out_place.clone())
            .ok_or_else(|| format!("inline assembly {template}"))?;
        let (dst, t) = self.place(&out)?;
        let n = size(t)?;
        let x = self.tmp(n, 8);
        let known = |mnemonic: &str, rest: &str| {
            text.contains(mnemonic) && text.contains(rest) && operands.len() <= 2
        };
        // On x86-64 `mov` can be much else, so there the whole has to fit: `mov {}, qword ptr [{}]`,
        // and `mov {}, fs:0` or on Windows `mov {}, gs:[0x30]`.
        let mov = |rest: &str| {
            text.starts_with("[String(mov)") && text.ends_with(rest) && !text.contains("Some(") && n == 8
        };
        let load = mov("String(])]") && text.contains("String(,qwordptr[)") && operands.len() == 2;
        if load || known("String(ldr)", "String(,[)") && n == 8 {
            let p = operands
                .iter()
                .find_map(|o| o.in_value.clone())
                .ok_or("assembly input")?;
            let (p, _) = self.operand(&p)?;
            self.e(Op::Load, 8, x, p, 0)
        } else if ((mov("String(,fs:0)]") || mov("String(,gs:[0x30])]")) && operands.len() == 1)
            || (known("String(mrs)", "tpidr") && text.contains("_el0") && n == 8)
        {
            self.e(Op::Intr, intr::thread_register, x, 0, 8)
        } else {
            return Err(format!("inline assembly {template}"));
        }
        self.write(dst, x, n)
    }
}
