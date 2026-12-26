#![deny(unsafe_op_in_unsafe_fn)]

use std::alloc::Layout;
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

#[repr(align(256))]
struct Bytes([MaybeUninit<u8>; 4096]);

struct Arena {
    claimed: AtomicBool,
    bytes: UnsafeCell<Bytes>,
}

// SAFETY: the atomic claim hands out the buffer exactly once.
unsafe impl Sync for Arena {}

impl Arena {
    const fn new() -> Self {
        Self {
            claimed: AtomicBool::new(false),
            bytes: UnsafeCell::new(Bytes([MaybeUninit::uninit(); 4096])),
        }
    }

    fn allocate(&'static self, layout: Layout) -> *mut u8 {
        assert!(layout.size() <= 4096);
        assert!(layout.align() <= 256);
        assert!(!self.claimed.swap(true, Ordering::Relaxed));
        // SAFETY: single exclusive claim.
        unsafe { (*self.bytes.get()).0.as_mut_ptr().cast() }
    }

    unsafe fn count(&self) -> u32 {
        // SAFETY: generated repr(C) headers start with RefCount(AtomicU32).
        unsafe { (&*self.bytes.get().cast::<AtomicU32>()).load(Ordering::Relaxed) }
    }
}

struct Probe(&'static AtomicUsize);
impl Drop for Probe {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[datarc::record(tag = StaticValTag::Payload)]
struct StaticPayload {
    fixed: Probe,
    #[datarc(len = u16)]
    items: [Probe],
}

#[datarc::tagged]
enum StaticVal {
    Null,
    True,
    False,
    Payload(StaticPayload),
}

/// Checks that static tagged records and static unit variants mix freely with
/// heap-allocated records and never update refcounts or drop static contents.
#[test]
fn static_tagged_records_and_unit_variants_are_immortal() {
    static ARENA: Arena = Arena::new();
    static STATIC_DROPS: AtomicUsize = AtomicUsize::new(0);
    static HEAP_DROPS: AtomicUsize = AtomicUsize::new(0);

    // SAFETY: ARENA provides a unique permanent aligned buffer.
    let static_rec = unsafe {
        StaticPayload::new_static(
            |layout| ARENA.allocate(layout),
            Probe(&STATIC_DROPS),
            [Probe(&STATIC_DROPS), Probe(&STATIC_DROPS)],
        )
    };
    let static_val = StaticVal::from(static_rec);
    assert_eq!(static_val.tag(), StaticValTag::Payload);
    static_val.with_enum(|value| match value {
        StaticValEnum::Payload(payload) => assert_eq!(payload.items().len(), 2),
        _ => unreachable!(),
    });

    // Unit variants are permanently allocated and share identical addresses per variant.
    let null1 = StaticVal::from(StaticValEnum::Null);
    let null2 = StaticVal::from(StaticValEnum::Null);
    let t = StaticVal::from(StaticValEnum::True);
    let f = StaticVal::from(StaticValEnum::False);
    assert!(null1.ptr_eq(&null2));
    assert!(!null1.ptr_eq(&t));
    assert!(!t.ptr_eq(&f));
    assert_eq!(null1.tag(), StaticValTag::Null);
    assert_eq!(t.tag(), StaticValTag::True);
    assert_eq!(f.tag(), StaticValTag::False);

    let heap_val = StaticVal::from(StaticPayload::new(Probe(&HEAP_DROPS), [Probe(&HEAP_DROPS)]));

    // Concurrent clones and drops of static handle and unit variants.
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let sv = static_val.clone();
            let nv = null1.clone();
            scope.spawn(move || {
                for _ in 0..64 {
                    let c = sv.clone();
                    assert_eq!(c.tag(), StaticValTag::Payload);
                    let owned = c.to_enum();
                    drop(owned);
                    drop(c);

                    let nc = nv.clone();
                    assert_eq!(nc.tag(), StaticValTag::Null);
                    assert!(matches!(nc.into_enum(), StaticValEnum::Null));
                }
            });
        }
    });

    // Mix static, unit, and heap values in one array and drop them all.
    let mixed = [heap_val, static_val.clone(), null1, null2, t, f];
    drop(mixed);
    assert_eq!(HEAP_DROPS.load(Ordering::Relaxed), 2);
    assert_eq!(STATIC_DROPS.load(Ordering::Relaxed), 0);

    // Convert back to concrete record and drop the last handle.
    let restored = StaticPayload::try_from(static_val).ok().unwrap();
    assert_eq!(restored.items().len(), 2);
    drop(restored);
    assert_eq!(STATIC_DROPS.load(Ordering::Relaxed), 0);
    // SAFETY: ARENA remains initialized forever with the immortal sentinel.
    assert_eq!(unsafe { ARENA.count() }, u32::MAX);
}

#[test]
fn failed_static_construction_of_tagged_record_drops_values_without_freeing() {
    static ARENA: Arena = Arena::new();
    static DROPS: AtomicUsize = AtomicUsize::new(0);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ARENA provides a unique aligned buffer; panic cleans up initialized values.
        unsafe {
            StaticPayload::new_static(
                |layout| ARENA.allocate(layout),
                Probe(&DROPS),
                (0..3).map(|i| {
                    assert_ne!(i, 1, "boom");
                    Probe(&DROPS)
                }),
            )
        }
    }));
    assert!(result.is_err());
    assert!(ARENA.claimed.load(Ordering::Relaxed));
    assert_eq!(DROPS.load(Ordering::Relaxed), 2);
}
