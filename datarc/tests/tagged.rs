#![deny(unsafe_op_in_unsafe_fn)]

use datarc::TaggedRecord;
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Arc;

struct Counted(Arc<AtomicUsize>);
impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, AtomicOrdering::Relaxed);
    }
}

#[datarc::record(tag = ValueTag::Text)]
struct Text {
    probe: Counted,
    text: str,
}

#[datarc::record(tag = ValueTag::Numbers)]
struct Numbers {
    #[datarc(len = u16)]
    items: [i32],
}

#[datarc::record(tag = ValueTag::Empty)]
struct EmptyRec {}

#[datarc::tagged]
enum Value {
    Unit,
    Text(Text),
    Numbers(Numbers),
    Empty(EmptyRec),
}

fn borrow_text(value: &Value) -> Option<&str> {
    Some(<&Text>::try_from(value).ok()?.text())
}

#[test]
fn ownership_escaping_borrows_and_conversions() {
    assert_eq!(std::mem::size_of::<Value>(), std::mem::size_of::<usize>());
    assert_eq!(
        std::mem::size_of::<Option<Value>>(),
        std::mem::size_of::<usize>()
    );
    assert_eq!(std::mem::size_of::<ValueTag>(), 1);

    let drops = Arc::new(AtomicUsize::new(0));
    let record = Text::new(Counted(drops.clone()), "hello");
    let text_addr = record.text().as_ptr();

    // Consuming From<Record> -> Handle -> Enum -> Handle -> TryFrom<Handle>
    let handle: Value = record.into();
    assert_eq!(handle.tag(), ValueTag::Text);
    assert_eq!(borrow_text(&handle), Some("hello"));
    // Borrowed TryFrom hit & miss
    let text_ref: &Text = (&handle).try_into().ok().unwrap();
    assert_eq!(text_ref.text().as_ptr(), text_addr);
    assert_eq!(<&Numbers>::try_from(&handle).err(), Some(ValueTag::Text));

    // Consuming TryFrom miss preserves ownership without dropping
    let handle = Numbers::try_from(handle).err().unwrap();
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 0);

    // Round-trip through owned enum and back
    let owned: ValueEnum = handle.into_enum();
    assert_eq!(owned.tag(), ValueTag::Text);
    assert!(matches!(&owned, ValueEnum::Text(_)));
    let handle = Value::from(owned);

    // Cloning shares the same underlying allocation
    let shared = handle.clone();
    assert!(handle.ptr_eq(&shared));
    let cloned_enum: ValueEnum = handle.to_enum();
    let from_borrowed_enum = Value::from(&cloned_enum);
    assert!(from_borrowed_enum.ptr_eq(&handle));
    let from_ref = handle.with_enum(|value| Value::from(value));
    assert!(from_ref.ptr_eq(&handle));
    let owned_from_ref = handle.with_enum(Clone::clone);
    let text_ref2: &Text = (&handle).try_into().ok().unwrap();
    let from_record_ref = Value::from(text_ref2);
    assert!(from_record_ref.ptr_eq(&handle));

    drop((
        shared,
        cloned_enum,
        from_borrowed_enum,
        from_ref,
        owned_from_ref,
        from_record_ref,
    ));
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 0);

    // Consuming TryFrom hit transfers ownership to concrete record
    let restored: Text = Text::try_from(handle).ok().unwrap();
    assert_eq!(restored.text().as_ptr(), text_addr);
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 0);
    drop(restored);
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 1);

    // Unit variant & empty record
    let unit = Value::from(ValueEnum::Unit);
    assert_eq!(unit.tag(), ValueTag::Unit);
    assert!(unit.with_enum(|value| matches!(value, ValueEnum::Unit)));
    assert!(matches!(unit.to_enum(), ValueEnum::Unit));
    assert!(matches!(unit.clone().into_enum(), ValueEnum::Unit));
    assert_eq!(<&Text>::try_from(&unit).err(), Some(ValueTag::Unit));

    let empty = Value::from(EmptyRec::new());
    assert_eq!(empty.tag(), ValueTag::Empty);
    assert!(EmptyRec::try_from(empty).is_ok());
}

/// Checks that consuming conversions do not change the reference count at offset 0.
#[test]
fn consuming_conversions_do_not_update_refcount() {
    let raw_count = |handle: &Value| -> u32 {
        // Clone a pointer to observe the atomic refcount at offset 0.
        let cloned = handle.clone();
        let ptr = match cloned.into_enum() {
            ValueEnum::Numbers(n) => n.into_raw(),
            _ => unreachable!(),
        };
        // SAFETY: offset 0 holds RefCount(AtomicU32); ptr owns one unit.
        let count = unsafe { (&*ptr.cast::<AtomicU32>().as_ptr()).load(AtomicOrdering::Relaxed) };
        // Restore and drop the temporary unit.
        // SAFETY: ptr came from Numbers::into_raw above.
        drop(unsafe { Numbers::from_raw(ptr) });
        // Subtract 1 for the temporary clone we held while reading.
        count - 1
    };

    let nums = Numbers::new([1, 2, 3]);
    let handle = Value::from(nums);
    assert_eq!(raw_count(&handle), 1);

    handle.with_enum(|value| {
        assert_eq!(raw_count(&handle), 1);
        assert_eq!(<&Numbers>::try_from(value).unwrap().items(), &[1, 2, 3]);
    });
    assert_eq!(raw_count(&handle), 1);

    let handle = Text::try_from(handle).err().unwrap();
    assert_eq!(raw_count(&handle), 1);

    let owned = handle.into_enum();
    let handle = Value::from(owned);
    assert_eq!(raw_count(&handle), 1);

    let concrete = Numbers::try_from(handle).ok().unwrap();
    let handle = Value::from(concrete);
    assert_eq!(raw_count(&handle), 1);

    let shared = handle.clone();
    assert_eq!(raw_count(&handle), 2);
    drop(shared);
    assert_eq!(raw_count(&handle), 1);
}

#[test]
fn inspection_panic_leaves_the_handle_owning_its_record() {
    let drops = Arc::new(AtomicUsize::new(0));
    let handle = Value::from(Text::new(Counted(drops.clone()), "hello"));
    let result = std::panic::catch_unwind(|| {
        handle.with_enum(|_| panic!("inspection failed"));
    });
    assert!(result.is_err());
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 0);
    assert_eq!(borrow_text(&handle), Some("hello"));
    drop(handle);
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 1);
}

#[datarc::tagged]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Flag {
    Off,
    On,
}

#[test]
fn unit_only_enum_supports_inspection_and_traits() {
    let off = Flag::from(FlagEnum::Off);
    let on = Flag::from(FlagEnum::On);
    assert!(off < on);
    assert_eq!(on.with_enum(FlagEnum::tag), FlagTag::On);
    assert_eq!(hash_of(&on), hash_of(&FlagEnum::On));
    assert_eq!(off.into_enum(), FlagEnum::Off);
}

#[test]
fn enum_and_record_conversions_work_in_all_directions() {
    let nums = Numbers::new([10, 20]);
    let owned: ValueEnum = nums.into();
    assert_eq!(<&Text>::try_from(&owned).err(), Some(ValueTag::Numbers));
    let r: &Numbers = (&owned).try_into().unwrap();
    assert_eq!(r.items(), &[10, 20]);
    let owned = Text::try_from(owned).err().unwrap();
    let nums = Numbers::try_from(owned).ok().unwrap();
    let handle: Value = (&nums).into();
    assert!(nums.ptr_eq(<&Numbers>::try_from(&handle).unwrap()));
    let owned2: ValueEnum = (&handle).into();
    let owned3: ValueEnum = handle.into();
    assert_eq!(owned2.tag(), ValueTag::Numbers);
    assert_eq!(owned3.tag(), ValueTag::Numbers);
}

#[test]
fn concurrent_cloning_and_dropping_across_threads() {
    let drops = Arc::new(AtomicUsize::new(0));
    let handle = Value::from(Text::new(Counted(drops.clone()), "shared"));
    let unit = Value::from(ValueEnum::Unit);

    std::thread::scope(|scope| {
        for _ in 0..4 {
            let h = handle.clone();
            let u = unit.clone();
            scope.spawn(move || {
                for _ in 0..128 {
                    let c = h.clone();
                    assert_eq!(borrow_text(&c), Some("shared"));
                    drop(c);
                    let uc = u.clone();
                    assert_eq!(uc.tag(), ValueTag::Unit);
                    drop(uc);
                }
            });
        }
    });

    assert_eq!(drops.load(AtomicOrdering::Relaxed), 0);
    drop(handle);
    assert_eq!(drops.load(AtomicOrdering::Relaxed), 1);
}

struct PanicOnDrop(Arc<AtomicUsize>);
impl Drop for PanicOnDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, AtomicOrdering::SeqCst);
        panic!("intentional drop panic");
    }
}

#[datarc::record(tag = UnwindTag::Bomb)]
struct Bomb {
    first: PanicOnDrop,
    tail: [Counted],
}

#[datarc::tagged]
enum Unwind {
    Bomb(Bomb),
}

#[test]
fn unwinding_final_drop_still_cleans_up_tail_and_header() {
    let panic_drops = Arc::new(AtomicUsize::new(0));
    let tail_drops = Arc::new(AtomicUsize::new(0));
    let handle = Unwind::from(Bomb::new(
        PanicOnDrop(panic_drops.clone()),
        [Counted(tail_drops.clone()), Counted(tail_drops.clone())],
    ));
    let shared = handle.clone();
    // Non-final drop does not run destructors.
    drop(handle);
    assert_eq!(panic_drops.load(AtomicOrdering::SeqCst), 0);
    assert_eq!(tail_drops.load(AtomicOrdering::SeqCst), 0);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(shared)));
    assert!(result.is_err());
    assert_eq!(panic_drops.load(AtomicOrdering::SeqCst), 1);
    assert_eq!(tail_drops.load(AtomicOrdering::SeqCst), 2);
}

// Custom names + traits + eq(ptr_eq) + Hash consistency.
#[derive(Clone)]
struct TrackedKey {
    value: u32,
    eq_calls: Rc<Cell<usize>>,
}

impl PartialEq for TrackedKey {
    fn eq(&self, other: &Self) -> bool {
        self.eq_calls.set(self.eq_calls.get() + 1);
        self.value == other.value
    }
}
impl Eq for TrackedKey {}
impl PartialOrd for TrackedKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for TrackedKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.value.cmp(&other.value)
    }
}
impl Hash for TrackedKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}
impl std::fmt::Debug for TrackedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Key({})", self.value)
    }
}

#[datarc::record(tag = ItemKind::Alpha)]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Alpha {
    key: TrackedKey,
}

#[datarc::record(tag = ItemKind::Beta)]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Beta {
    label: str,
}

#[datarc::tagged(owned = ItemOwned, tag = ItemKind)]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[datarc(eq(ptr_eq))]
enum Item {
    Nil,
    Alpha(Alpha),
    Beta(Beta),
}

fn hash_of(v: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

#[test]
fn traits_custom_names_ptr_eq_and_hash_consistency() {
    let calls = Rc::new(Cell::new(0));
    let a1 = Item::from(Alpha::new(TrackedKey {
        value: 1,
        eq_calls: calls.clone(),
    }));
    let a1_shared = a1.clone();
    let a1_distinct = Item::from(Alpha::new(TrackedKey {
        value: 1,
        eq_calls: calls.clone(),
    }));
    let a2 = Item::from(Alpha::new(TrackedKey {
        value: 2,
        eq_calls: calls.clone(),
    }));
    let beta = Item::from(Beta::new("hi"));
    let nil = Item::from(ItemOwned::Nil);

    // eq(ptr_eq) skips field equality on shared allocations
    assert!(a1 == a1_shared);
    assert!(!(a1 != a1_shared));
    assert_eq!(calls.get(), 0);

    // Tag mismatch skips field equality
    assert!(a1 != beta);
    assert!(a1 != nil);
    assert_eq!(calls.get(), 0);

    // Distinct allocations with same tag compare fields
    assert_eq!(a1, a1_distinct);
    assert_ne!(a1, a2);
    assert_eq!(calls.get(), 2);

    // Ordering matches variant order then payload
    assert!(nil < a1);
    assert!(a1 < a2);
    assert!(a2 < beta);
    assert_eq!(a1.cmp(&a1_distinct), Ordering::Equal);
    assert_eq!(a1.with_enum(|a| a2.with_enum(|b| a.cmp(b))), Ordering::Less);
    assert_eq!(a1.to_enum().cmp(&beta.to_enum()), Ordering::Less);

    // Debug and Hash agree across the handle and ordinary enum
    for item in [&nil, &a1, &beta] {
        let owned = item.to_enum();
        assert_eq!(format!("{item:?}"), format!("{owned:?}"));
        assert_eq!(hash_of(item), hash_of(&owned));
    }
    assert_eq!(format!("{nil:?}"), "Nil");
    assert_eq!(format!("{a1:?}"), "Alpha(Alpha { key: Key(1) })");
    assert_eq!(format!("{beta:?}"), "Beta(Beta { label: \"hi\" })");
}

// Configurable discriminant widths and >256 variants.
#[datarc::record(tag = Wide16Tag::V0)]
#[derive(Debug, PartialEq, Eq, Hash)]
struct Wide16Rec {
    v: u8,
}

macro_rules! define_wide16 {
    ($($variant:ident),* $(,)?) => {
        #[datarc::tagged(repr = u16)]
        #[derive(Debug, PartialEq, Eq, Hash)]
        enum Wide16 {
            V0(Wide16Rec),
            $($variant,)*
        }
    };
}

// 260 variants total (1 record + 259 units) > 256, proving u16 works cleanly.
define_wide16!(
    U001, U002, U003, U004, U005, U006, U007, U008, U009, U010, U011, U012, U013, U014, U015, U016,
    U017, U018, U019, U020, U021, U022, U023, U024, U025, U026, U027, U028, U029, U030, U031, U032,
    U033, U034, U035, U036, U037, U038, U039, U040, U041, U042, U043, U044, U045, U046, U047, U048,
    U049, U050, U051, U052, U053, U054, U055, U056, U057, U058, U059, U060, U061, U062, U063, U064,
    U065, U066, U067, U068, U069, U070, U071, U072, U073, U074, U075, U076, U077, U078, U079, U080,
    U081, U082, U083, U084, U085, U086, U087, U088, U089, U090, U091, U092, U093, U094, U095, U096,
    U097, U098, U099, U100, U101, U102, U103, U104, U105, U106, U107, U108, U109, U110, U111, U112,
    U113, U114, U115, U116, U117, U118, U119, U120, U121, U122, U123, U124, U125, U126, U127, U128,
    U129, U130, U131, U132, U133, U134, U135, U136, U137, U138, U139, U140, U141, U142, U143, U144,
    U145, U146, U147, U148, U149, U150, U151, U152, U153, U154, U155, U156, U157, U158, U159, U160,
    U161, U162, U163, U164, U165, U166, U167, U168, U169, U170, U171, U172, U173, U174, U175, U176,
    U177, U178, U179, U180, U181, U182, U183, U184, U185, U186, U187, U188, U189, U190, U191, U192,
    U193, U194, U195, U196, U197, U198, U199, U200, U201, U202, U203, U204, U205, U206, U207, U208,
    U209, U210, U211, U212, U213, U214, U215, U216, U217, U218, U219, U220, U221, U222, U223, U224,
    U225, U226, U227, U228, U229, U230, U231, U232, U233, U234, U235, U236, U237, U238, U239, U240,
    U241, U242, U243, U244, U245, U246, U247, U248, U249, U250, U251, U252, U253, U254, U255, U256,
    U257, U258, U259
);

#[test]
fn large_u16_enum_and_tag_repr_roundtrips() {
    assert_eq!(std::mem::size_of::<Wide16Tag>(), 2);
    assert_eq!(std::mem::size_of::<Wide16>(), std::mem::size_of::<usize>());
    assert_eq!(
        std::mem::size_of::<Option<Wide16>>(),
        std::mem::size_of::<usize>()
    );
    let last = Wide16::from(Wide16Enum::U259);
    assert_eq!(last.tag(), Wide16Tag::U259);
    assert_eq!(u16::from(last.tag()), 259);
    assert_eq!(Wide16Tag::try_from(259u16), Ok(Wide16Tag::U259));
    assert_eq!(Wide16Tag::try_from(260u16), Err(260u16));

    let rec = Wide16::from(Wide16Rec::new(7));
    assert_eq!(rec.tag(), Wide16Tag::V0);
    assert_eq!(u16::from(rec.tag()), 0);
    assert_eq!(Wide16Tag::try_from(0u16), Ok(Wide16Tag::V0));
    rec.with_enum(|value| match value {
        Wide16Enum::V0(r) => assert_eq!(*r.v(), 7),
        _ => panic!("wrong variant"),
    });
}

// Generics, lifetimes, const generics, and non-Clone payloads.
struct NonClone(u32);

#[datarc::record(tag = GenericTag::Leaf)]
struct GenericLeaf<'data, T, const N: usize> {
    text: &'data str,
    value: T,
    bytes: [u8; N],
}

#[datarc::tagged]
enum Generic<'data, T, const N: usize = 2> {
    Empty,
    Leaf(GenericLeaf<'data, T, N>),
}

#[test]
fn generics_lifetimes_and_non_clone_payloads() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Generic<'static, u32>>();

    let text = String::from("borrowed");
    let handle: Generic<'_, NonClone> =
        GenericLeaf::new(text.as_str(), NonClone(42), [1, 2]).into();
    // Both owners are Clone even when T is not.
    let owned: GenericEnum<'_, NonClone> = handle.to_enum();
    let owned_clone = owned.clone();
    handle.with_enum(|value| {
        let GenericEnum::Leaf(leaf) = value else {
            panic!("expected Leaf")
        };
        assert_eq!(*leaf.text(), "borrowed");
        assert_eq!(leaf.value().0, 42);
        assert_eq!(leaf.bytes(), &[1, 2]);
        assert!(leaf.ptr_eq(<&GenericLeaf<'_, NonClone, 2>>::try_from(&handle).unwrap()));
    });
    drop((owned, owned_clone));
}

// Mutable tagged records preserve their tag across copy-on-write mutation.
#[datarc::record(tag = MutValTag::Buf)]
struct MutBuf {
    #[datarc(mut)]
    label: str,
    #[datarc(mut, len = u8)]
    bytes: [u8],
}

#[datarc::tagged]
enum MutVal {
    Buf(MutBuf),
}

#[test]
fn mutable_tagged_record_preserves_tag_after_cow() {
    let original = MutVal::from(MutBuf::new("abc", [1, 2, 3]));
    let shared = original.clone();
    let mut owned = MutBuf::try_from(original).ok().unwrap();
    owned.label_mut().make_ascii_uppercase();
    owned.bytes_mut()[0] = 9;
    let updated = MutVal::from(owned);
    assert!(!updated.ptr_eq(&shared));
    assert_eq!(updated.tag(), MutValTag::Buf);
    let a = <&MutBuf>::try_from(&shared).unwrap();
    let b = <&MutBuf>::try_from(&updated).unwrap();
    assert_eq!(a.label(), "abc");
    assert_eq!(a.bytes(), &[1, 2, 3]);
    assert_eq!(b.label(), "ABC");
    assert_eq!(b.bytes(), &[9, 2, 3]);
}

// Manual trait impls work when derives are omitted.
#[datarc::record(tag = CustomFmtTag::Num)]
struct CustomNum {
    n: u32,
}

#[datarc::tagged]
enum CustomFmt {
    Zero,
    Num(CustomNum),
}

impl std::fmt::Debug for CustomFmt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with_enum(|value| match value {
            CustomFmtEnum::Zero => f.write_str("0"),
            CustomFmtEnum::Num(v) => write!(f, "#{}", v.n()),
        })
    }
}

#[test]
fn manual_trait_impl_without_derive() {
    assert_eq!(format!("{:?}", CustomFmt::from(CustomFmtEnum::Zero)), "0");
    assert_eq!(format!("{:?}", CustomFmt::from(CustomNum::new(7))), "#7");
}
