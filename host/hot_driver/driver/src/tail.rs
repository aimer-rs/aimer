//! Lets a live struct gain and lose fields, and a live enum gain variants.
//!
//! Every ordinary struct of the user crate gets one hidden pointer after its fields, its *tail*.
//! The first build records where rustc put each field. A patch build (`ABC_PATCH`) hands rustc
//! the recorded places again, so existing values stay valid where they are, and puts each new
//! field in a block of its own that the tail leads to. The VM makes the block when an old value
//! is first asked for a new field, with the field's `Default`.
//!
//! An enum gets a one-byte tag of its own at offset 0, then the fields of each variant, then the tail. A
//! variant keeps its tag for good. Constants come from rustc with rustc's numbers and are translated.
//!
//! The record in the file named by `ABC_LAYOUTS` only ever grows until a build without `ABC_PATCH`.
use crate::names;
use bc::{HashMap, HashSet};
use bc::{NO_TAIL, Ser, Tail, TailSlot, Variant};
use rustc_abi::{
    Align, BackendRepr, FieldIdx, FieldsShape, Integer, LayoutData, Primitive, Scalar, Size,
    TagEncoding, VariantIdx, VariantLayout, Variants, WrappingRange,
};
use rustc_middle::{
    ty::{
        self, PseudoCanonicalInput, TyCtxt, TypeVisitableExt,
        layout::{LayoutError, TyAndLayout},
    },
    util::Providers,
};
use rustc_public::{
    mir::mono::Instance,
    rustc_internal::{internal, stable},
    ty::{RigidTy, Ty, TyKind},
};
use std::sync::{LazyLock, Mutex, OnceLock};

/// Where a field added by a patch is, as far as rustc knows. Interpreted code never uses it; a
/// constant that builds such a struct fails to evaluate, and the build starts over without a record.
const NOWHERE: u64 = 1 << 40;
/// Bytes at the start of a block, see `Block` in the VM.
pub const HEADER: u32 = 24;

/// What this build knows about one type: its record, and the slot of each field. An enum has the
/// same for each variant instead, in source order, along with where the variant is in the record.
#[derive(Clone)]
pub struct Known {
    pub tail: Tail,
    pub fields: Vec<usize>,
    pub variants: Vec<(usize, Known)>,
    /// rustc's number for each variant.
    pub numbers: Vec<u32>,
}
impl Known {
    fn new(tail: Tail, fields: Vec<usize>) -> Known {
        Known {
            tail,
            fields,
            variants: vec![],
            numbers: vec![],
        }
    }
    pub fn is_enum(&self) -> bool {
        !self.variants.is_empty()
    }
    pub fn tag(&self, v: usize) -> u32 {
        self.tail.variants[self.variants[v].0].tag
    }
    /// Whether some variant's tag is not rustc's number for it.
    pub fn renumbered(&self) -> bool {
        (0..self.variants.len()).any(|v| self.tag(v) != self.numbers[v])
    }
    /// The record holding the fields of variant `v`, or of the struct itself, and its name.
    pub fn part(self, key: String, v: Option<usize>) -> Option<(String, Known)> {
        if !self.is_enum() {
            return Some((key, self));
        }
        let (r, k) = &self.variants[v?];
        Some((format!("{key}::{}", self.tail.variants[*r].name), k.clone()))
    }
}
#[derive(Default)]
struct State {
    base: HashMap<String, Tail>,
    known: HashMap<String, Known>,
    made: HashSet<usize>,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        base: if std::env::var_os("ABC_PATCH").is_some() {
            path()
                .and_then(|p| std::fs::read(p).ok())
                .map(|b| {
                    Vec::<(String, Tail)>::r(&mut b.as_slice())
                        .into_iter()
                        .collect()
                })
                .unwrap_or_default()
        } else {
            HashMap::default()
        },
        ..State::default()
    })
});
type Query = for<'tcx> fn(
    TyCtxt<'tcx>,
    PseudoCanonicalInput<'tcx, ty::Ty<'tcx>>,
) -> Result<TyAndLayout<'tcx>, &'tcx LayoutError<'tcx>>;
static RUSTC: OnceLock<Query> = OnceLock::new();

fn path() -> Option<String> {
    std::env::var("ABC_LAYOUTS").ok().filter(|p| !p.is_empty())
}
pub fn enabled() -> bool {
    path().is_some()
}
pub fn install(p: &mut Providers) {
    let _ = RUSTC.set(p.queries.layout_of);
    p.queries.layout_of = layout_of;
}

/// The name of a type whose layout is ours, and whether it is `Copy`. Copies of a `Copy` value would
/// share one tail, so such a struct is left alone and such an enum has no tail. The exact layout of a
/// `repr` type is somebody's business. A struct that may end in something unsized has to agree with the
/// layout rustc gives its unsized form.
fn eligible<'tcx>(
    tcx: TyCtxt<'tcx>,
    env: ty::TypingEnv<'tcx>,
    t: ty::Ty<'tcx>,
) -> Option<(String, bool)> {
    let t = names::erased(tcx, t);
    if t.has_non_region_param() || t.has_aliases() {
        return None;
    }
    let ty::Adt(d, _) = t.kind() else { return None };
    let r = d.repr();
    if d.is_union()
        || !d.did().is_local()
        || r.c()
        || r.transparent()
        || r.simd()
        || r.packed()
        || r.align.is_some()
        || r.int.is_some()
    {
        return None;
    }
    if d.is_struct()
        && let Some(f) = d.non_enum_variant().fields.iter().last()
        && !tcx
            .type_of(f.did)
            .instantiate_identity()
            .skip_normalization()
            .is_sized(tcx, ty::TypingEnv::non_body_analysis(tcx, d.did()))
    {
        return None;
    }
    if d.is_enum() && (d.variants().is_empty() || d.discriminants(tcx).any(|(_, n)| n.val > 255)) {
        return None;
    }
    let copy = tcx.type_is_copy_modulo_regions(env, t);
    if copy && d.is_struct() {
        return None;
    }
    Some((names::of(tcx, t), copy))
}
fn same(a: &TailSlot, b: &TailSlot) -> bool {
    a.removed == 0 && a.name == b.name && a.ty == b.ty
}
/// Puts fields one after the other from `from` on, small ones first. Returns the end and the alignment.
fn place(fields: &mut [TailSlot], from: u32) -> (u32, u32) {
    let mut order: Vec<usize> = (0..fields.len()).collect();
    order.sort_by_key(|i| fields[*i].align);
    let (mut end, mut align) = (from, 1);
    for i in order {
        let f = &mut fields[i];
        f.offset = end.next_multiple_of(f.align);
        end = f.offset + f.size;
        align = align.max(f.align)
    }
    (end, align)
}
/// Keeps the recorded place of every field in `now` that has one. Fails when a field kept its name and
/// type but not its size, because then it contains something that cannot be patched.
fn merge(b: &Tail, now: Vec<TailSlot>) -> Option<Known> {
    if !now.iter().all(|f| {
        b.slots
            .iter()
            .all(|s| !same(s, f) || (s.size, s.align) == (f.size, f.align))
    }) {
        return None;
    }
    let mut t = b.clone();
    let g = t.blocks.len() as u32 + 1;
    let mut changed = false;
    for s in t.slots.iter_mut().filter(|s| s.removed == 0) {
        if !now.iter().any(|f| same(s, f)) {
            s.removed = g;
            changed = true
        }
    }
    let (mut size, mut align) = (HEADER, 8);
    let fields = now
        .into_iter()
        .map(|f| {
            t.slots.iter().position(|s| same(s, &f)).unwrap_or_else(|| {
                changed = true;
                let at = size.next_multiple_of(f.align);
                size = at + f.size;
                align = align.max(f.align);
                t.slots.push(TailSlot {
                    generation: g,
                    offset: at,
                    ..f
                });
                t.slots.len() - 1
            })
        })
        .collect();
    if changed {
        t.blocks.push((size.next_multiple_of(align), align))
    }
    Some(Known::new(t, fields))
}
type Named = (String, u32, Vec<TailSlot>);
fn new_enum(variants: Vec<Named>, copy: bool) -> Known {
    // Room for two eight-byte numbers lets a `Copy` enum with data gain a variant with a little more.
    let (mut end, mut align) = if copy && variants.iter().any(|v| v.2.iter().any(|f| f.size > 0)) {
        (24, 8)
    } else {
        (1, 1)
    };
    let variants: Vec<Named> = variants
        .into_iter()
        .map(|(n, d, mut f)| {
            let (e, a) = place(&mut f, 1);
            end = end.max(e);
            align = align.max(a);
            (n, d, f)
        })
        .collect();
    let at = if copy {
        NO_TAIL
    } else {
        align = align.max(8);
        let at = end.next_multiple_of(8);
        end = at + 8;
        at
    };
    let part = |slots| Tail {
        size: end.next_multiple_of(align),
        align,
        at,
        slots,
        blocks: vec![],
        variants: vec![],
    };
    let mut k = Known::new(part(vec![]), vec![]);
    for (i, (name, tag, slots)) in variants.into_iter().enumerate() {
        let body = part(slots);
        k.numbers.push(tag);
        k.variants
            .push((i, Known::new(body.clone(), (0..body.slots.len()).collect())));
        k.tail.variants.push(Variant {
            name,
            tag,
            gone: false,
            body,
        })
    }
    k
}
/// Fits the variants of the source into the recorded layout, or gives up.
fn merge_enum(b: &Tail, variants: Vec<Named>, copy: bool) -> Option<Known> {
    if b.variants.is_empty() || copy != (b.at == NO_TAIL) {
        return None;
    }
    let mut k = Known::new(b.clone(), vec![]);
    for (name, number, mut fields) in variants {
        k.numbers.push(number);
        if let Some(i) = k
            .tail
            .variants
            .iter()
            .position(|v| !v.gone && v.name == name)
        {
            let part = merge(&k.tail.variants[i].body, fields)?;
            if copy && !part.tail.blocks.is_empty() {
                return None;
            }
            k.tail.variants[i].body = part.tail.clone();
            k.variants.push((i, part));
            continue;
        }
        // No value has this variant yet, so its fields may go wherever there is room.
        let used = |t: u32| k.tail.variants.iter().any(|v| v.tag == t);
        let tag = if !used(number) {
            number
        } else {
            (0..256).find(|t| !used(*t))?
        };
        let (end, align) = place(&mut fields, 1);
        let mut body = Tail {
            slots: vec![],
            blocks: vec![],
            variants: vec![],
            ..b.clone()
        };
        if end > if copy { b.size } else { b.at } || align > b.align {
            if copy {
                return None;
            }
            let (end, align) = place(&mut fields, HEADER);
            let align = align.max(8);
            for f in &mut fields {
                f.generation = 1
            }
            body.blocks.push((end.next_multiple_of(align), align))
        }
        body.slots = fields;
        k.variants.push((
            k.tail.variants.len(),
            Known::new(body.clone(), (0..body.slots.len()).collect()),
        ));
        k.tail.variants.push(Variant {
            name,
            tag,
            gone: false,
            body,
        });
    }
    let live: Vec<usize> = k.variants.iter().map(|v| v.0).collect();
    for (i, v) in k.tail.variants.iter_mut().enumerate() {
        v.gone |= !live.contains(&i)
    }
    Some(k)
}
fn layout_of<'tcx>(
    tcx: TyCtxt<'tcx>,
    q: PseudoCanonicalInput<'tcx, ty::Ty<'tcx>>,
) -> Result<TyAndLayout<'tcx>, &'tcx LayoutError<'tcx>> {
    let l = RUSTC.get().unwrap()(tcx, q)?;
    let ty::Adt(d, _) = l.ty.kind() else {
        return Ok(l);
    };
    // The query asks itself again for a normalized type, whose layout is already done.
    if l.layout.is_unsized()
        || (d.is_struct() && l.layout.size().bytes() == 0)
        || l.layout.is_uninhabited()
        || STATE
            .lock()
            .unwrap()
            .made
            .contains(&(l.layout.0.0 as *const _ as usize))
    {
        return Ok(l);
    }
    let Some((name, copy)) = eligible(tcx, q.typing_env, l.ty) else {
        return Ok(l);
    };
    let ty::Adt(_, args) = names::erased(tcx, l.ty).kind() else {
        unreachable!()
    };
    let mut variants: Vec<Named> = vec![];
    for (v, def) in d.variants().iter_enumerated() {
        let mut slots = vec![];
        for f in &def.fields {
            let t = tcx.normalize_erasing_regions(q.typing_env, f.ty(tcx, *args));
            let fl = tcx.layout_of(q.typing_env.as_query_input(t))?;
            if fl.layout.is_uninhabited() {
                return Ok(l);
            }
            slots.push(TailSlot {
                name: f.name.to_string(),
                ty: names::of(tcx, t),
                generation: 0,
                offset: 0,
                size: fl.size.bytes() as u32,
                align: fl.align.bytes() as u32,
                removed: 0,
                drop: None,
                default: false,
            });
        }
        variants.push((
            def.name.to_string(),
            if d.is_enum() {
                d.discriminant_for_variant(tcx, v).val as u32
            } else {
                0
            },
            slots,
        ));
    }
    let mut state = STATE.lock().unwrap();
    let base = state.base.get(&name);
    let known = if d.is_enum() {
        base.and_then(|b| merge_enum(b, variants.clone(), copy))
            .unwrap_or_else(|| new_enum(variants, copy))
    } else {
        let FieldsShape::Arbitrary { offsets, .. } = l.layout.fields() else {
            return Ok(l);
        };
        let mut now = variants.pop().unwrap().2;
        for (f, o) in now.iter_mut().zip(offsets) {
            f.offset = o.bytes() as u32
        }
        base.and_then(|b| merge(b, now.clone())).unwrap_or_else(|| {
            let at = l.layout.size().bytes().next_multiple_of(8) as u32;
            let align = l.layout.align().bytes().max(8) as u32;
            Known::new(
                Tail {
                    size: (at + 8).next_multiple_of(align),
                    align,
                    at,
                    slots: now.clone(),
                    blocks: vec![],
                    variants: vec![],
                },
                (0..now.len()).collect(),
            )
        })
    };
    let align = Align::from_bytes(known.tail.align as u64).unwrap();
    let size = Size::from_bytes(known.tail.size as u64);
    let shape = |k: &Known| FieldsShape::Arbitrary {
        offsets: k
            .fields
            .iter()
            .map(|i| {
                let s = &k.tail.slots[*i];
                Size::from_bytes(if s.generation == 0 {
                    s.offset as u64
                } else {
                    NOWHERE
                })
            })
            .collect(),
        in_memory_order: (0..k.fields.len()).map(FieldIdx::from_usize).collect(),
    };
    let whole = |fields, variants| LayoutData {
        fields,
        variants,
        backend_repr: BackendRepr::Memory { sized: true },
        // A field that holds a niche may be removed later, so none is offered.
        largest_niche: None,
        uninhabited: false,
        align,
        size,
        max_repr_align: None,
        unadjusted_abi_align: align,
        repr_c: false,
        randomization_seed: l.layout.randomization_seed,
    };
    let layout = tcx.mk_layout(if known.is_enum() {
        let parts = known
            .variants
            .iter()
            .enumerate()
            .map(|(i, (_, k))| {
                VariantLayout::from_layout(whole(
                    shape(k),
                    Variants::Single {
                        index: VariantIdx::from_usize(i),
                    },
                ))
            })
            .collect();
        whole(
            FieldsShape::Arbitrary {
                offsets: [Size::ZERO].into_iter().collect(),
                in_memory_order: [FieldIdx::ZERO].into_iter().collect(),
            },
            Variants::Multiple {
                tag: Scalar::Initialized {
                    value: Primitive::Int(Integer::I8, false),
                    valid_range: WrappingRange { start: 0, end: 255 },
                },
                tag_encoding: TagEncoding::Direct,
                tag_field: FieldIdx::ZERO,
                variants: parts,
            },
        )
    } else {
        whole(shape(&known), l.layout.variants().clone())
    });
    state.made.insert(layout.0.0 as *const _ as usize);
    state.known.insert(name, known);
    Ok(TyAndLayout { ty: l.ty, layout })
}

thread_local!(static KEYS: std::cell::RefCell<HashMap<Ty, Option<String>>> = Default::default());
/// The record of a struct with a tail.
pub fn of(t: Ty) -> Option<(String, Known)> {
    let t = names::real(t);
    let TyKind::RigidTy(RigidTy::Adt(d, _)) = t.kind() else {
        return None;
    };
    if !enabled() || !rustc_public::CrateDef::krate(&d).is_local {
        return None;
    }
    let key = match KEYS.with_borrow(|k| k.get(&t).cloned()) {
        Some(k) => k,
        None => {
            let _ = t.layout(); // makes the record
            let k = ty::tls::with(|tcx| {
                let i = internal(tcx, t);
                eligible(tcx, ty::TypingEnv::fully_monomorphized(), i).map(|x| x.0)
            })
            .filter(|k| STATE.lock().unwrap().known.contains_key(k));
            KEYS.with_borrow_mut(|m| m.insert(t, k.clone()));
            k
        }
    }?;
    let known = STATE.lock().unwrap().known.get(&key).cloned()?;
    Some((key, known))
}
/// Whether this build placed any field outside its struct.
pub fn extended() -> bool {
    STATE.lock().unwrap().known.values().any(|k| {
        !k.tail.blocks.is_empty() || k.variants.iter().any(|v| !v.1.tail.blocks.is_empty())
    })
}
/// The record this build follows.
pub fn base() -> HashMap<String, Tail> {
    STATE.lock().unwrap().base.clone()
}
/// Whether this build has a record to follow. Without one, every variant has rustc's number.
pub fn patching() -> bool {
    !STATE.lock().unwrap().base.is_empty()
}
pub fn default_of(t: Ty) -> Option<Instance> {
    ty::tls::with(|tcx| {
        use rustc_trait_selection::infer::{InferCtxtExt, TyCtxtInferExt};
        let env = ty::TypingEnv::fully_monomorphized();
        let t = internal(tcx, t);
        let d = tcx.get_diagnostic_item(rustc_span::sym::Default)?;
        let infer = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        if !infer
            .type_implements_trait(d, [t], env.param_env)
            .must_apply_modulo_regions()
        {
            return None;
        }
        let f = tcx.associated_item_def_ids(d)[0];
        Some(stable(ty::Instance::expect_resolve(
            tcx,
            env,
            f,
            tcx.mk_args(&[t.into()]),
            rustc_span::DUMMY_SP,
        )))
    })
}
/// Fills in what is only known after lowering, and returns every record this build used.
pub fn finish(facts: &HashMap<(String, usize), (Option<String>, bool)>) -> Vec<(String, Tail)> {
    let mut s = STATE.lock().unwrap();
    let fill = |key: &str, t: &mut Tail| {
        for (i, slot) in t.slots.iter_mut().enumerate() {
            if let Some((drop, default)) = facts.get(&(key.to_owned(), i)) {
                slot.drop = drop.clone();
                slot.default = *default
            }
        }
    };
    for (k, v) in &mut s.known {
        fill(k, &mut v.tail);
        for x in &mut v.tail.variants {
            fill(&format!("{k}::{}", x.name), &mut x.body)
        }
    }
    let mut all: Vec<_> = s
        .known
        .iter()
        .map(|(k, v)| (k.clone(), v.tail.clone()))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}
/// Writes the record for the next patch build, keeping structs this build did not meet.
pub fn save(used: &[(String, Tail)]) {
    let Some(p) = path() else { return };
    let mut all = STATE.lock().unwrap().base.clone();
    all.extend(used.iter().cloned());
    let mut out = vec![];
    all.into_iter().collect::<Vec<_>>().w(&mut out);
    std::fs::write(p, out).unwrap();
}
