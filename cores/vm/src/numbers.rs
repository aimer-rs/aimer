//! Arithmetic and conversions on values in a stack frame.
use aimer_bytecode::{bin, ty as sc};
use std::ptr;

macro_rules! int {
    ($t:ty, $op:expr, $a:expr, $b:expr, $c:expr) => {{
        let (x, y) = (
            ptr::read_unaligned($b as *const $t),
            ptr::read_unaligned($c as *const $t),
        );
        macro_rules! w {
            ($v:expr) => {
                ptr::write_unaligned($a.cast(), $v)
            };
        }
        match $op {
            bin::ADD => w!(x.wrapping_add(y)),
            bin::SUB => w!(x.wrapping_sub(y)),
            bin::MUL => w!(x.wrapping_mul(y)),
            bin::DIV => match x.checked_div(y) {
                Some(v) => w!(v),
                None => return false,
            },
            bin::REM => match x.checked_rem(y) {
                Some(v) => w!(v),
                None => return false,
            },
            bin::XOR => w!(x ^ y),
            bin::AND => w!(x & y),
            bin::OR => w!(x | y),
            bin::SHL => w!(x.wrapping_shl(y as u32)),
            bin::SHR => w!(x.wrapping_shr(y as u32)),
            bin::EQ => w!(x == y),
            bin::NE => w!(x != y),
            bin::LT => w!(x < y),
            bin::LE => w!(x <= y),
            bin::GE => w!(x >= y),
            bin::GT => w!(x > y),
            _ => w!(x.cmp(&y)),
        }
    }};
}
macro_rules! flt {
    ($t:ty, $op:expr, $a:expr, $b:expr, $c:expr) => {{
        let (x, y) = (
            ptr::read_unaligned($b as *const $t),
            ptr::read_unaligned($c as *const $t),
        );
        macro_rules! w {
            ($v:expr) => {
                ptr::write_unaligned($a.cast(), $v)
            };
        }
        match $op {
            bin::ADD => w!(x + y),
            bin::SUB => w!(x - y),
            bin::MUL => w!(x * y),
            bin::DIV => w!(x / y),
            bin::REM => w!(x % y),
            bin::EQ => w!(x == y),
            bin::NE => w!(x != y),
            bin::LT => w!(x < y),
            bin::LE => w!(x <= y),
            bin::GE => w!(x >= y),
            bin::GT => w!(x > y),
            _ => return false,
        }
    }};
}
#[inline(always)]
pub unsafe fn binary(k: u16, a: *mut u8, b: *const u8, c: *const u8) -> bool {
    unsafe {
        let o = k >> 8;
        match k & 255 {
            sc::I32 => int!(i32, o, a, b, c),
            sc::U64 => int!(u64, o, a, b, c),
            sc::I64 => int!(i64, o, a, b, c),
            sc::U8 => int!(u8, o, a, b, c),
            sc::U32 => int!(u32, o, a, b, c),
            sc::I8 => int!(i8, o, a, b, c),
            sc::I16 => int!(i16, o, a, b, c),
            sc::U16 => int!(u16, o, a, b, c),
            sc::I128 => int!(i128, o, a, b, c),
            sc::U128 => int!(u128, o, a, b, c),
            sc::F32 => flt!(f32, o, a, b, c),
            _ => flt!(f64, o, a, b, c),
        }
    }
    true
}
#[inline(always)]
pub unsafe fn checked(k: u16, a: *mut u8, b: *const u8, c: *const u8) {
    unsafe {
        macro_rules! g {
            ($t:ty) => {{
                let (x, y) = (
                    ptr::read_unaligned(b as *const $t),
                    ptr::read_unaligned(c as *const $t),
                );
                let (v, o) = match k >> 8 {
                    bin::ADD => x.overflowing_add(y),
                    bin::SUB => x.overflowing_sub(y),
                    _ => x.overflowing_mul(y),
                };
                ptr::write_unaligned(a.cast(), v);
                *a.add(size_of::<$t>()) = o as u8
            }};
        }
        match k & 255 {
            sc::I32 => g!(i32),
            sc::U64 => g!(u64),
            sc::I64 => g!(i64),
            sc::U8 => g!(u8),
            sc::U32 => g!(u32),
            sc::I8 => g!(i8),
            sc::I16 => g!(i16),
            sc::U16 => g!(u16),
            sc::I128 => g!(i128),
            _ => g!(u128),
        }
    }
}
#[inline]
pub unsafe fn cast(k: u16, a: *mut u8, b: *const u8) {
    unsafe {
        let (from, to) = (k >> 8, k & 255);
        macro_rules! r {
            ($t:ty) => {
                ptr::read_unaligned(b as *const $t)
            };
        }
        macro_rules! to {
            ($v:expr) => {{
                let v = $v;
                macro_rules! w {
                    ($t:ty) => {
                        ptr::write_unaligned(a.cast(), v as $t)
                    };
                }
                match to {
                    sc::I8 => w!(i8),
                    sc::I16 => w!(i16),
                    sc::I32 => w!(i32),
                    sc::I64 => w!(i64),
                    sc::I128 => w!(i128),
                    sc::U8 => w!(u8),
                    sc::U16 => w!(u16),
                    sc::U32 => w!(u32),
                    sc::U64 => w!(u64),
                    sc::U128 => w!(u128),
                    sc::F32 => w!(f32),
                    _ => w!(f64),
                }
            }};
        }
        match from {
            sc::I8 => to!(r!(i8)),
            sc::I16 => to!(r!(i16)),
            sc::I32 => to!(r!(i32)),
            sc::I64 => to!(r!(i64)),
            sc::I128 => to!(r!(i128)),
            sc::U8 => to!(r!(u8)),
            sc::U16 => to!(r!(u16)),
            sc::U32 => to!(r!(u32)),
            sc::U64 => to!(r!(u64)),
            sc::U128 => to!(r!(u128)),
            sc::F32 => to!(r!(f32)),
            _ => to!(r!(f64)),
        }
    }
}
