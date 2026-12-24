//! Constants hold enums with rustc's numbering. Where a variant's tag differs (see `tail`), it is
//! replaced here, which takes knowing the type of every byte.
use crate::{G, tail};
use bc::HashMap;
use rustc_public::{CrateDefType, abi::*, mir::alloc::GlobalAlloc, ty::*};

type R<T> = Result<T, String>;
struct Walk<'a> {
    a: &'a Allocation,
    bytes: &'a mut [u8],
    inner: HashMap<usize, Ty>,
}
fn shape(t: Ty) -> R<LayoutShape> {
    t.layout().map(|l| l.shape()).map_err(|e| format!("{e:?}"))
}
fn offset(f: &FieldsShape, i: usize) -> usize {
    match f {
        FieldsShape::Arbitrary { offsets } => offsets[i].bytes(),
        _ => 0,
    }
}
fn captures(a: &GenericArgs) -> Vec<Ty> {
    a.0.iter()
        .filter_map(|a| a.ty().copied())
        .filter_map(|t| match t.kind() {
            TyKind::RigidTy(RigidTy::Tuple(ts)) => Some(ts),
            _ => None,
        })
        .last()
        .unwrap_or_default()
}
impl G {
    /// Translates the bytes of a constant of type `t`. Returns the type of what each pointer in it that needs the same leads to.
    pub fn renumber(&mut self, a: &Allocation, bytes: &mut [u8], t: Ty) -> R<HashMap<usize, Ty>> {
        if !tail::patching() || !self.renumbers(t) {
            return Ok(HashMap::default());
        }
        let mut w = Walk {
            a,
            bytes,
            inner: HashMap::default(),
        };
        self.walk(&mut w, t, 0)?;
        Ok(w.inner)
    }
    /// Whether a value of this type may hold or lead to a renumbered enum.
    fn renumbers(&mut self, t: Ty) -> bool {
        if let Some(r) = self.renumbers.get(&t) {
            return *r;
        }
        // A no is certain for everything on the way once it is for `t`.
        let mut seen = vec![];
        let r = self.leads(t, &mut seen);
        if r {
            self.renumbers.insert(t, true);
        } else {
            self.renumbers.extend(seen.into_iter().map(|t| (t, false)))
        }
        r
    }
    fn leads(&self, t: Ty, seen: &mut Vec<Ty>) -> bool {
        if let Some(r) = self.renumbers.get(&t) {
            return *r;
        }
        if seen.contains(&t) {
            return false;
        }
        seen.push(t);
        let TyKind::RigidTy(r) = t.kind() else {
            return false;
        };
        match r {
            RigidTy::Adt(d, a) => {
                tail::of(t).is_some_and(|k| k.1.renumbered())
                    || d.variants().iter().any(|v| {
                        v.fields()
                            .iter()
                            .any(|f| self.leads(f.ty_with_args(&a), seen))
                    })
            }
            RigidTy::Tuple(ts) => ts.into_iter().any(|t| self.leads(t, seen)),
            RigidTy::Closure(_, a) => captures(&a).into_iter().any(|t| self.leads(t, seen)),
            RigidTy::Array(t, _)
            | RigidTy::Slice(t)
            | RigidTy::Pat(t, _)
            | RigidTy::Ref(_, t, _)
            | RigidTy::RawPtr(t, _) => self.leads(t, seen),
            RigidTy::Dynamic(..) => true,
            _ => false,
        }
    }
    fn walk(&mut self, w: &mut Walk, t: Ty, at: usize) -> R<()> {
        if !self.renumbers(t) {
            return Ok(());
        }
        let TyKind::RigidTy(r) = t.kind() else {
            return Ok(());
        };
        match r {
            RigidTy::Adt(d, a) if d.kind() == AdtKind::Enum => {
                let s = shape(t)?;
                if let Some((_, k)) = tail::of(t) {
                    if w.a.bytes[at].is_none() {
                        return Ok(());
                    }
                    let n = w.bytes[at] as u32;
                    let v = k
                        .numbers
                        .iter()
                        .position(|x| *x == n)
                        .ok_or("a constant with an unknown variant")?;
                    w.bytes[at] = k.tag(v) as u8;
                    return self.variant(w, &s, &d, &a, v, at);
                }
                let Some(v) = active(w, &s, &d, at)? else {
                    return Ok(());
                };
                self.variant(w, &s, &d, &a, v, at)
            }
            RigidTy::Adt(d, a) if d.kind() == AdtKind::Struct => {
                let s = shape(t)?;
                for (i, f) in d.variants()[0].fields().iter().enumerate() {
                    self.walk(w, f.ty_with_args(&a), at + offset(&s.fields, i))?
                }
                Ok(())
            }
            // Which field of a union is in use is not known. Memory still to be filled is fine, and so is the function of a `LazyLock`.
            RigidTy::Adt(..) => {
                let n = shape(t)?.size.bytes();
                if w.a.bytes[at..at + n].iter().all(|b| b.is_none())
                    || w.a
                        .provenance
                        .ptrs
                        .iter()
                        .any(|p| (at..at + n).contains(&p.0))
                {
                    Ok(())
                } else {
                    Err(format!(
                        "a constant union that may hold a changed enum: `{t}`"
                    ))
                }
            }
            RigidTy::Tuple(ts) => {
                let s = shape(t)?;
                for (i, t) in ts.into_iter().enumerate() {
                    self.walk(w, t, at + offset(&s.fields, i))?
                }
                Ok(())
            }
            RigidTy::Closure(_, a) => {
                let s = shape(t)?;
                for (i, t) in captures(&a).into_iter().enumerate() {
                    self.walk(w, t, at + offset(&s.fields, i))?
                }
                Ok(())
            }
            RigidTy::Array(e, _) | RigidTy::Slice(e) => {
                let n = shape(e)?.size.bytes();
                let end = if let RigidTy::Slice(_) = r {
                    w.bytes.len()
                } else {
                    at + shape(t)?.size.bytes()
                };
                if n > 0 {
                    for i in (at..end).step_by(n) {
                        self.walk(w, e, i)?
                    }
                }
                Ok(())
            }
            RigidTy::Pat(t, _) => self.walk(w, t, at),
            RigidTy::Ref(_, p, _) | RigidTy::RawPtr(p, _) => {
                let to = |at: usize| {
                    w.a.provenance
                        .ptrs
                        .iter()
                        .find(|p| p.0 == at)
                        .map(|p| GlobalAlloc::from(p.1.0))
                };
                if to(at).is_none() {
                    return Ok(());
                }
                let p = if let TyKind::RigidTy(RigidTy::Dynamic(..)) = p.kind() {
                    match to(at + 8) {
                        Some(GlobalAlloc::VTable(t, _)) => t,
                        _ => return Ok(()),
                    }
                } else {
                    p
                };
                w.inner.insert(at, p);
                Ok(())
            }
            _ => Ok(()),
        }
    }
    fn variant(
        &mut self,
        w: &mut Walk,
        s: &LayoutShape,
        d: &AdtDef,
        a: &GenericArgs,
        v: usize,
        at: usize,
    ) -> R<()> {
        for (i, f) in d.variants()[v].fields().iter().enumerate() {
            let o = match &s.variants {
                VariantsShape::Multiple { variants, .. } => variants[v].offsets[i].bytes(),
                _ => offset(&s.fields, i),
            };
            self.walk(w, f.ty_with_args(a), at + o)?
        }
        Ok(())
    }
}
/// The variant of an enum laid out by rustc, such as `Option`.
fn active(w: &Walk, s: &LayoutShape, d: &AdtDef, at: usize) -> R<Option<usize>> {
    use rustc_public_bridge::IndexedVal;
    Ok(match &s.variants {
        VariantsShape::Empty => None,
        VariantsShape::Single { index } => Some(index.to_index()),
        VariantsShape::Multiple {
            tag,
            tag_encoding,
            tag_field,
            ..
        } => {
            let (Scalar::Initialized { value, .. } | Scalar::Union { value }) = tag;
            let n = match value {
                Primitive::Int { length, .. } => length.bits() / 8,
                Primitive::Pointer(_) => 8,
                _ => return Err("float tag".into()),
            };
            let at = at + offset(&s.fields, *tag_field);
            if n > 8 {
                return Err("128-bit tag".into());
            }
            if w.a.bytes[at..at + n].iter().any(|b| b.is_none()) {
                return Ok(None);
            }
            let mut x = [0; 8];
            x[..n].copy_from_slice(
                &w.a.bytes[at..at + n]
                    .iter()
                    .map(|b| b.unwrap())
                    .collect::<Vec<_>>(),
            );
            let x = u64::from_le_bytes(x);
            let mask = if n == 8 { u64::MAX } else { (1 << (n * 8)) - 1 };
            match tag_encoding {
                TagEncoding::Direct => Some(
                    (0..d.variants().len())
                        .find(|v| {
                            d.discriminant_for_variant(VariantIdx::to_val(*v)).val as u64 & mask
                                == x
                        })
                        .ok_or("unknown tag")?,
                ),
                TagEncoding::Niche {
                    untagged_variant,
                    niche_variants,
                    niche_start,
                } => {
                    let (a, b) = (
                        niche_variants.start().to_index(),
                        niche_variants.end().to_index(),
                    );
                    let r = x.wrapping_sub(*niche_start as u64) & mask;
                    // A pointer to something is never a niche.
                    Some(
                        if !w.a.provenance.ptrs.iter().any(|p| p.0 == at) && r <= (b - a) as u64 {
                            a + r as usize
                        } else {
                            untagged_variant.to_index()
                        },
                    )
                }
            }
        }
    })
}
