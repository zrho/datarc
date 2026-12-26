//! Non-Send types in ordinary fields cannot cross threads.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { value: std::rc::Rc<u8> }
//! fn require_send<T: Send>() {}
//! require_send::<Record>();
//! ```
//!
//! Non-Send types in arrays cannot cross threads either.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { values: [std::rc::Rc<u8>] }
//! fn require_send<T: Send>() {}
//! require_send::<Record>();
//! ```
//!
//! Array elements must also be Sync for the shared handle to be Send.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { values: [std::cell::Cell<u8>] }
//! fn require_send<T: Send>() {}
//! require_send::<Record>();
//! ```
//!
//! Shared handles containing non-Sync elements cannot be shared by reference.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { values: [std::cell::Cell<u8>] }
//! fn require_sync<T: Sync>() {}
//! require_sync::<Record>();
//! ```
//!
//! An accessor cannot outlive its handle.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { values: [u8] }
//! let values = { let record = Record::new(vec![1]); record.values() };
//! assert_eq!(values, &[1]);
//! ```
//!
//! Borrowed array elements cannot outlive their source.
//! ```compile_fail
//! #[datarc::record]
//! struct Record<'data> { values: [&'data str] }
//! let record = { let text = String::from("hello"); Record::new(vec![text.as_str()]) };
//! assert_eq!(record.values(), &["hello"]);
//! ```
//!
//! Private fields generate private accessors.
//! ```compile_fail,E0624
//! mod inner {
//!     #[datarc::record]
//!     pub struct Record { value: u8 }
//! }
//! let record = inner::Record::new(1);
//! let _ = record.value();
//! ```
//!
//! The declaring module cannot reach the shared allocation through its owner.
//! ```compile_fail,E0616
//! #[datarc::record]
//! struct Record { value: u8 }
//! fn main() { let _ = Record::new(1).__datarc; }
//! ```
//!
//! Child modules cannot reach the header either.
//! ```compile_fail,E0616
//! #[datarc::record]
//! struct Record { value: u8 }
//! mod child {
//!     fn inspect(record: &super::Record) { let _ = record.__datarc.get(); }
//! }
//! fn main() {}
//! ```
//!
//! Naming the implementation module does not grant access to its storage.
//! ```compile_fail,E0603
//! #[datarc::record]
//! struct Record { value: u8 }
//! fn main() { let _ = std::mem::size_of::<__datarc_Record::__DatarcStorage_Record>(); }
//! ```
//!
//! Internal constructors and copy-on-write helpers are private.
//! ```compile_fail,E0624
//! #[datarc::record]
//! struct Record { value: u8 }
//! fn main() {
//!     let _ = unsafe { Record::__datarc_construct(datarc::__private::allocate, false, 1) };
//! }
//! ```
//!
//! ```compile_fail,E0624
//! #[datarc::record]
//! struct Record { #[datarc(mut)] value: u8 }
//! fn main() { Record::new(1).__datarc_make_mut(); }
//! ```
//!
//! A handle's pointer cannot be copied out, even by the declaring module.
//! ```compile_fail,E0616
//! #[datarc::tagged]
//! enum Value { Empty }
//! fn main() { let _ = Value::from(ValueEnum::Empty).__ptr; }
//! ```
//!
//! Descendants cannot manufacture a handle from an erased pointer.
//! ```compile_fail,E0451
//! #[datarc::tagged]
//! enum Value { Empty }
//! mod child {
//!     fn forge(ptr: datarc::__private::TaggedPtr) -> super::Value {
//!         super::Value { __ptr: ptr, __marker: std::marker::PhantomData }
//!     }
//! }
//! fn main() {}
//! ```
//!
//! Only generated conversions can borrow an ownership unit or obtain unit storage.
//! ```compile_fail,E0624
//! #[datarc::tagged]
//! enum Value { Empty }
//! fn main() { let _ = unsafe { Value::from(ValueEnum::Empty).__datarc_enum() }; }
//! ```
//!
//! ```compile_fail,E0624
//! #[datarc::tagged]
//! enum Value { Empty }
//! fn main() { let _ = ValueTag::Empty.__datarc_unit_ptr(); }
//! ```
//!
//! Reference count updates are private to the runtime.
//! ```compile_fail,E0624
//! datarc::__private::RefCount::default().dec();
//! ```
//!
//! ```compile_fail,E0624
//! datarc::__private::RefCount::default().inc();
//! ```
//!
//! Iterators with unknown lengths require explicit collection first.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { values: [u8] }
//! let _ = Record::new((0..10).filter(|n| n % 2 == 0));
//! ```
//!
//! Stored references retain their own payload lifetime in the generated owner.
//! ```compile_fail
//! #[datarc::record]
//! struct Record<'data> { text: &'data str }
//! let owner = { let text = String::from("payload"); Record::new(text.as_str()) };
//! assert_eq!(*owner.text(), "payload");
//! ```
//!
//! Custom permanent allocation requires the caller to uphold an unsafe contract.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { value: u32 }
//! let _ = Record::new_static(|_| std::ptr::null_mut(), 1);
//! ```
//!
//! Permanent storage does not extend lifetimes of borrowed payloads.
//! ```compile_fail
//! #[datarc::record]
//! struct Record<'data> { text: &'data str }
//! let owner = {
//!     let text = String::from("payload");
//!     unsafe { Record::new_static(|layout| std::alloc::alloc(layout), text.as_str()) }
//! };
//! assert_eq!(*owner.text(), "payload");
//! ```
//!
//! Hash caching requires each field to implement Hash.
//! ```compile_fail
//! struct NotHash;
//! #[datarc::record]
//! #[datarc(hash)]
//! struct Record { value: NotHash }
//! # fn main() {
//! let _ = Record::new(NotHash);
//! # }
//! ```
//!
//! A custom hasher must implement Hasher and Default.
//! ```compile_fail
//! #[derive(Default)]
//! struct NotAHasher;
//! #[datarc::record]
//! #[derive(Hash)]
//! #[datarc(hash, hasher = NotAHasher)]
//! struct Record { value: u32 }
//! # fn main() {
//! let _ = Record::new(42);
//! # }
//! ```
//!
//! Owners do not gain Debug without an explicit derive.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { value: u32 }
//! fn require<T: std::fmt::Debug>() {}
//! require::<Record>();
//! ```
//!
//! Owners do not gain PartialEq without an explicit derive.
//! ```compile_fail
//! #[datarc::record]
//! struct Record { value: u32 }
//! fn require<T: PartialEq>() {}
//! require::<Record>();
//! ```
//!
//! Pointer-shortcut equality requires Eq, even when the record has PartialEq.
//! ```compile_fail
//! #[datarc::record]
//! #[derive(PartialEq)]
//! #[datarc(eq(ptr_eq))]
//! struct Record { value: f64 }
//! let owner = Record::new(f64::NAN);
//! let _ = owner == owner.clone();
//! ```
//!
//! Conditional ordering also requires Eq when pointer equality is enabled.
//! ```compile_fail
//! #[datarc::record]
//! #[derive(PartialEq, PartialOrd)]
//! #[datarc(eq(ptr_eq))]
//! struct Record<T> { value: T }
//! let owner = Record::new(f64::NAN);
//! let _ = owner.partial_cmp(&owner);
//! ```
//!
//! PartialEq alone does not enable Eq on the owner.
//! ```compile_fail
//! #[datarc::record]
//! #[derive(PartialEq)]
//! struct Record { value: u32 }
//! fn require<T: Eq>() {}
//! require::<Record>();
//! ```
//!
//! Equality does not enable PartialOrd on the owner.
//! ```compile_fail
//! #[datarc::record]
//! #[derive(PartialEq, Eq)]
//! struct Record { value: u32 }
//! fn require<T: PartialOrd>() {}
//! require::<Record>();
//! ```
//!
//! PartialOrd does not enable Ord on the owner.
//! ```compile_fail
//! #[datarc::record]
//! #[derive(PartialEq, Eq, PartialOrd)]
//! struct Record { value: u32 }
//! fn require<T: Ord>() {}
//! require::<Record>();
//! ```
//!
//! Untagged records cannot participate in a tagged enum.
//! ```compile_fail
//! #[datarc::record]
//! struct Plain { value: u32 }
//! #[datarc::tagged]
//! enum Value { Plain(Plain) }
//! # fn main() {}
//! ```
//!
//! A record tagged for one enum cannot be used in another tagged enum.
//! ```compile_fail
//! #[datarc::record(tag = FirstTag::Item)]
//! struct Item { value: u32 }
//! #[datarc::tagged]
//! enum First { Item(Item) }
//! #[datarc::tagged]
//! enum Second { Item(Item) }
//! # fn main() {}
//! ```
//!
//! A record whose declared tag does not match its enum variant fails at compile time.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Second)]
//! struct First { value: u32 }
//! #[datarc::record(tag = ValueTag::First)]
//! struct Second { value: u32 }
//! #[datarc::tagged]
//! enum Value { First(First), Second(Second) }
//! # fn main() {}
//! ```
//!
//! Generic tagged enums also reject mismatched record tags at compile time.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Second)]
//! struct First<T> { value: T }
//! #[datarc::record(tag = ValueTag::First)]
//! struct Second<T> { value: T }
//! #[datarc::tagged]
//! enum Value<T> { First(First<T>), Second(Second<T>) }
//! # fn main() {
//! let _ = Value::from(First::new(1u32));
//! # }
//! ```
//!
//! Type aliases cannot bypass the distinct-record-per-variant requirement.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::First)]
//! struct Rec { value: u32 }
//! type Alias = Rec;
//! #[datarc::tagged]
//! enum Value { First(Rec), Second(Alias) }
//! # fn main() {}
//! ```
//!
//! A record cannot declare a tag from an arbitrary enum that does not implement Tag.
//! ```compile_fail
//! #[repr(u8)]
//! #[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
//! enum NotATag { A }
//! #[datarc::record(tag = NotATag::A)]
//! struct Item { value: u32 }
//! # fn main() {}
//! ```
//!
//! Tagged handles retain non-Send payload restrictions.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Item)]
//! struct Item { value: std::rc::Rc<u8> }
//! #[datarc::tagged]
//! enum Value { Item(Item) }
//! fn send<T: Send>() {}
//! # fn main() {
//! send::<Value>();
//! # }
//! ```
//!
//! Tagged handles retain non-Sync payload restrictions.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Item)]
//! struct Item { value: std::cell::Cell<u8> }
//! #[datarc::tagged]
//! enum Value { Item(Item) }
//! fn sync<T: Sync>() {}
//! # fn main() {
//! sync::<Value>();
//! # }
//! ```
//!
//! A reference to the temporary enum cannot escape the callback.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Text)]
//! struct Text { value: str }
//! #[datarc::tagged]
//! enum Value { Text(Text) }
//! # fn main() {
//! let handle = Value::from(Text::new("hello"));
//! let borrowed = handle.with_enum(|value| match value {
//!     ValueEnum::Text(t) => t.value(),
//! });
//! println!("{borrowed}");
//! # }
//! ```
//!
//! A borrowed record cannot outlive the owning tagged handle.
//! ```compile_fail,E0597
//! #[datarc::record(tag = ValueTag::Text)]
//! struct Text { value: str }
//! #[datarc::tagged]
//! enum Value { Text(Text) }
//! # fn main() {
//! let borrowed: &str = {
//!     let handle = Value::from(Text::new("hello"));
//!     <&Text>::try_from(&handle).unwrap().value()
//! };
//! println!("{borrowed}");
//! # }
//! ```
//!
//! Tagged handles preserve the lifetime of borrowed payloads.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Text)]
//! struct Text<'data> { value: &'data str }
//! #[datarc::tagged]
//! enum Value<'data> { Text(Text<'data>) }
//! # fn main() {
//! let handle = {
//!     let text = String::from("borrowed");
//!     Value::from(Text::new(text.as_str()))
//! };
//! drop(handle);
//! # }
//! ```
//!
//! Pointer-shortcut equality on tagged enums requires Eq on all variants.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Float)]
//! #[derive(PartialEq)]
//! struct Float { value: f64 }
//! #[datarc::tagged]
//! #[derive(PartialEq)]
//! #[datarc(eq(ptr_eq))]
//! enum Value { Float(Float) }
//! # fn main() {
//! let v = Value::from(Float::new(f64::NAN));
//! let _ = v == v.clone();
//! # }
//! ```
//!
//! Deriving Eq on a tagged enum requires Eq on all variants.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Float)]
//! #[derive(PartialEq)]
//! struct Float { value: f64 }
//! #[datarc::tagged]
//! #[derive(PartialEq, Eq)]
//! enum Value { Float(Float) }
//! # fn main() {}
//! ```
//!
//! Tagged handles do not gain Debug without an explicit derive.
//! ```compile_fail
//! #[datarc::record(tag = ValueTag::Item)]
//! #[derive(Debug)]
//! struct Item { value: u32 }
//! #[datarc::tagged]
//! enum Value { Item(Item) }
//! fn require<T: std::fmt::Debug>() {}
//! # fn main() {
//! require::<Value>();
//! # }
//! ```
//!
//! The tagged attribute cannot be used on structs.
//! ```compile_fail
//! #[datarc::tagged]
//! struct Value { value: u32 }
//! ```
