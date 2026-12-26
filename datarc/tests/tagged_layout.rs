#![deny(unsafe_op_in_unsafe_fn)]

use datarc::{PackedPointer, Tag, TagRepr, TaggedRecord};
use std::alloc::Layout;
use std::cell::Cell;
use std::mem::{align_of, size_of};
use std::sync::atomic::AtomicUsize;

#[datarc::record]
struct UnrelatedEmpty {}

#[datarc::record]
struct UnrelatedU64 {
    value: u64,
}

#[datarc::record(tag = CompactTag::Unit)]
#[derive(Hash)]
struct CompactUnit {}

#[datarc::record(tag = CompactTag::Int)]
#[derive(Hash)]
#[datarc(hash)]
struct CompactInt {
    value: i32,
}

#[datarc::record(tag = CompactTag::Ident)]
#[derive(Hash)]
#[datarc(hash)]
struct CompactIdent {
    #[datarc(len = u16)]
    name: str,
}

#[datarc::record(tag = CompactTag::Call)]
#[derive(Hash)]
#[datarc(hash)]
struct CompactCall {
    callee: Compact,
    #[datarc(len = u16)]
    args: [Compact],
}

#[derive(Hash)]
#[repr(align(64))]
struct Aligned64(u8);

#[datarc::record(tag = CompactTag::HighAlign)]
#[derive(Hash)]
struct CompactHighAlign {
    value: Aligned64,
}

#[datarc::tagged]
#[derive(Hash)]
enum Compact {
    Unit(CompactUnit),
    Int(CompactInt),
    Ident(CompactIdent),
    Call(CompactCall),
    HighAlign(CompactHighAlign),
}

fn capture_layout<T>(build: impl FnOnce(&mut dyn FnMut(Layout) -> *mut u8) -> T) -> Layout {
    let seen = Cell::new(None);
    let mut alloc = |layout: Layout| {
        seen.set(Some(layout));
        // SAFETY: retained for process lifetime as required by new_static.
        unsafe { std::alloc::alloc(layout) }
    };
    let owner = build(&mut alloc);
    drop(owner);
    seen.get().expect("allocator must have been called")
}

/// Checks pointer-sized handles/Options, natural alignment on tagged records,
/// padding-conscious packing after the tag, and zero overhead on unrelated records.
#[test]
fn tagged_allocation_layouts_avoid_unnecessary_padding_and_alignment() {
    let word = size_of::<usize>();
    let word_align = align_of::<usize>();

    // Pointer-sized handles and Options.
    assert_eq!(size_of::<Compact>(), word);
    assert_eq!(size_of::<Option<Compact>>(), word);
    assert_eq!(size_of::<CompactTag>(), 1);

    // Unrelated records retain their existing align(16) / PackedPointer layout with no tag field.
    let unrelated_empty = capture_layout(|a| unsafe { UnrelatedEmpty::new_static(a) });
    assert_eq!(unrelated_empty.align(), 16);
    assert_eq!(unrelated_empty.size(), 16);
    let unrelated_u64 = capture_layout(|a| unsafe { UnrelatedU64::new_static(a, 1) });
    assert_eq!(unrelated_u64.align(), 16);
    assert_eq!(unrelated_u64.size(), 16);
    let raw = UnrelatedEmpty::new().into_raw();
    assert_eq!(raw.addr().get() % 16, 0);
    // SAFETY: restore the ownership unit transferred above.
    drop(unsafe { UnrelatedEmpty::from_raw(raw) });

    // Tagged records use natural alignment (no forced align(16)).
    let unit_layout = capture_layout(|a| unsafe { CompactUnit::new_static(a) });
    assert_eq!(unit_layout.align(), word_align);
    assert_eq!(unit_layout.size(), 2 * word);

    // On 64-bit targets, verify exact tight packing of small fields & lengths after u8 tag.
    if word == 8 {
        // count(8) + tag(1) + pad(3) + i32(4) + hash(8) = 24 bytes (align 8), not 32 or 48.
        let int_layout = capture_layout(|a| unsafe { CompactInt::new_static(a, 42) });
        assert_eq!(int_layout.align(), 8);
        assert_eq!(int_layout.size(), 24);

        // count(8) + tag(1) + pad(1) + len_u16(2) + pad(4) + hash(8) = 24 bytes (align 8).
        let ident_layout = capture_layout(|a| unsafe { CompactIdent::new_static(a, "") });
        assert_eq!(ident_layout.align(), 8);
        assert_eq!(ident_layout.size(), 24);

        // count(8) + tag(1) + pad(1) + len_u16(2) + pad(4) + callee(8) + hash(8) = 32 bytes (align 8).
        let dummy = Compact::from(CompactUnit::new());
        let call_layout = capture_layout(|a| unsafe { CompactCall::new_static(a, dummy, []) });
        assert_eq!(call_layout.align(), 8);
        assert_eq!(call_layout.size(), 32);
    }

    // High-alignment payload fields still align properly and keep tag at HEADER_OFFSET.
    let high_layout = capture_layout(|a| unsafe { CompactHighAlign::new_static(a, Aligned64(5)) });
    assert_eq!(high_layout.align(), 64);
    let high = Compact::from(CompactHighAlign::new(Aligned64(9)));
    assert_eq!(high.tag(), CompactTag::HighAlign);
    match high.as_enum() {
        CompactRef::HighAlign(r) => assert_eq!(r.value().0, 9),
        _ => panic!("wrong variant"),
    }
}

macro_rules! check_width {
    ($mod_name:ident, $repr:ty) => {
        mod $mod_name {
            use super::*;

            #[datarc::record(tag = EnumTag::Rec)]
            pub struct Rec {
                pub payload: u32,
            }

            #[datarc::tagged(repr = $repr)]
            pub enum Enum {
                Unit,
                Rec(Rec),
            }

            pub fn verify() {
                assert_eq!(size_of::<EnumTag>(), size_of::<$repr>());
                assert_eq!(align_of::<EnumTag>(), align_of::<$repr>());
                assert_eq!(size_of::<Enum>(), size_of::<usize>());
                assert_eq!(size_of::<Option<Enum>>(), size_of::<usize>());

                // Inspect in-memory offset 0 (count) and HEADER_OFFSET (tag).
                let rec = Rec::new(0x1234_5678);
                let ptr = rec.into_raw();
                // SAFETY: ptr points to a live allocation of Rec with count=1 and tag=Rec.
                unsafe {
                    let count =
                        (&*ptr.cast::<AtomicUsize>().as_ptr()).load(std::sync::atomic::Ordering::Relaxed);
                    assert_eq!(count, 1);
                    let offset = <<EnumTag as Tag>::Repr as TagRepr>::HEADER_OFFSET;
                    let raw_tag = ptr.cast::<u8>().add(offset).cast::<$repr>().read();
                    assert_eq!(raw_tag, EnumTag::Rec as $repr);
                    let restored = Rec::from_raw(ptr);
                    let handle = Enum::from(restored);
                    assert_eq!(handle.tag(), EnumTag::Rec);
                    match handle.as_enum() {
                        EnumRef::Rec(r) => assert_eq!(*r.payload(), 0x1234_5678),
                        EnumRef::Unit => panic!("wrong variant"),
                    }
                }

                let unit = Enum::from(EnumEnum::Unit);
                assert_eq!(unit.tag(), EnumTag::Unit);
                assert_eq!(<$repr>::from(unit.tag()), 0);
            }
        }
    };
}

check_width!(w_u8, u8);
check_width!(w_u16, u16);
check_width!(w_u32, u32);
check_width!(w_u64, u64);
check_width!(w_usize, usize);

/// Checks all supported discriminant widths (u8, u16, u32, u64, usize) for
/// header offset, discriminant size, and pointer-sized handle/Option layout.
#[test]
fn all_discriminant_widths_verify_offsets_and_sizes() {
    w_u8::verify();
    w_u16::verify();
    w_u32::verify();
    w_u64::verify();
    w_usize::verify();
}
