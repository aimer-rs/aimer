//! Describes how rustc passes a function's arguments, for the calling conventions of AArch64 and of x86-64 on Linux.
//!
//! A descriptor is `[argument parts, result parts, part...]`. Each part names one register:
//! `argument << 24 | kind << 20 | size << 12 | offset within the value`.
use bc::part;
use rustc_public::abi::{
    ArgAbi, ArgExtension, FnAbi, IndirectMode, PassMode, Primitive, Reg, RegKind, Scalar, ValueRepr,
};

/// On AArch64.
const INT_REGS: usize = 8;
const FLOAT_REGS: usize = 8;
/// What the interpreter has room for.
const MOST: usize = 40;

fn scalar(value: Scalar, extend: ArgExtension) -> Result<(u32, u32), String> {
    let (Scalar::Initialized { value, .. } | Scalar::Union { value }) = value;
    Ok(match value {
        Primitive::Float { length } if length.bits() == 32 || length.bits() == 64 => {
            (part::FLOAT, length.bits() as u32 / 8)
        }
        Primitive::Float { length } => {
            return Err(format!("{}-bit float in a native call", length.bits()));
        }
        Primitive::Pointer(_) => (part::ZEXT, 8),
        Primitive::Int { length, .. } if length.bits() > 64 => {
            return Err("128-bit integer in a native call".into());
        }
        Primitive::Int { length, .. } => (
            if extend == ArgExtension::Sext {
                part::SEXT
            } else {
                part::ZEXT
            },
            length.bits() as u32 / 8,
        ),
    })
}

fn parts(index: usize, a: &ArgAbi, out: &mut Vec<u32>) -> Result<(), String> {
    let mut push = |kind: u32, size: u32, offset: u32| {
        out.push((index as u32) << 24 | kind << 20 | size << 12 | offset)
    };
    match (&a.mode, a.layout.shape().value_repr) {
        (PassMode::Ignore, _) => {}
        (PassMode::Direct(x), ValueRepr::Scalar(s)) => {
            let (k, n) = scalar(s, x.arg_extension())?;
            push(k, n, 0)
        }
        (PassMode::Pair(x, y), ValueRepr::ScalarPair { a, b, b_offset }) => {
            let (k, n) = scalar(a, x.arg_extension())?;
            push(k, n, 0);
            let (k, n) = scalar(b, y.arg_extension())?;
            push(k, n, b_offset.bytes() as u32);
        }
        (PassMode::Cast { cast, .. }, _) => {
            if cast.rest_offset.is_some() {
                return Err("mixed register aggregate in a native call".into());
            }
            let register = |r: &Reg| match r.kind {
                RegKind::Integer => Ok((part::ZEXT, 8)),
                RegKind::Float => Ok((part::FLOAT, r.size.bytes() as u32)),
                RegKind::Vector => Err("vector in a native call"),
            };
            // On x86-64 a C struct may begin with an integer and go on with a float, or the other way round.
            let mut first = 0;
            for r in &cast.prefix {
                let (kind, size) = register(r)?;
                if size != 8 {
                    return Err("mixed register aggregate in a native call".into());
                }
                push(kind, size, first);
                first += size
            }
            let (kind, unit) = register(&cast.rest.unit)?;
            let total = a.layout.shape().size.bytes() as u32;
            for offset in (first..total).step_by(unit as usize) {
                push(kind, unit.min(total - offset), offset)
            }
        }
        (PassMode::Indirect { mode: IndirectMode::OnStack, .. }, _) => {
            let shape = a.layout.shape();
            let total = shape.size.bytes() as u32;
            if shape.abi_align > 8 || total as usize > MOST * 8 {
                return Err("large or aligned aggregate on the stack in a native call".into());
            }
            for offset in (0..total).step_by(8) {
                push(part::STACK, 8.min(total - offset), offset)
            }
        }
        (PassMode::Indirect { .. }, _) => push(part::INDIRECT, 8, 0),
        (m, _) => return Err(format!("argument passing mode {m:?}")),
    }
    Ok(())
}

pub fn describe(abi: &FnAbi) -> Result<Vec<u32>, String> {
    if abi.c_variadic {
        return Err("variadic native call".into());
    }
    let (mut args, mut ret) = (vec![], vec![]);
    for (i, a) in abi.args.iter().enumerate() {
        parts(i, a, &mut args)?
    }
    parts(0, &abi.ret, &mut ret)?;
    let arm = rustc_middle::ty::tls::with(|tcx| tcx.sess.target.arch == rustc_target::spec::Arch::AArch64);
    // There an aggregate split over several registers moves to the stack as a unit; not modelled yet.
    let (mut ints, mut floats) = (0, 0);
    for (i, a) in abi.args.iter().enumerate() {
        let own: Vec<_> = args.iter().filter(|p| **p >> 24 == i as u32).collect();
        let f = own.iter().filter(|p| **p >> 20 & 15 == part::FLOAT).count();
        ints += own.len() - f;
        floats += f;
        if arm
            && own.len() > 1
            && matches!(a.mode, PassMode::Cast { .. })
            && (ints > INT_REGS || floats > FLOAT_REGS)
        {
            return Err("native call with an aggregate on the stack".into());
        }
    }
    if args.len() > MOST {
        return Err("native call with too many arguments".into());
    }
    let mut out = vec![args.len() as u32, ret.len() as u32];
    out.extend(args);
    out.extend(ret);
    Ok(out)
}

/// Whether the callee may modify the caller's copy of argument `i`.
pub fn is_indirect(abi: &FnAbi, i: usize) -> bool {
    matches!(
        abi.args[i].mode,
        PassMode::Indirect { mode: IndirectMode::Pointer, .. } | PassMode::IndirectUnsized { .. }
    )
}
