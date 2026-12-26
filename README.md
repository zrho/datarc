# datarc

`datarc` provides pointer-sized, atomically reference-counted owners for records
and enums. Records store values, variable-length arrays, and strings in one allocation;
enums store a variant tag either in the allocation header or in the pointer. Cloning
an owner shares its data without copying it.

## Records

Use `#[datarc::record]` on a named struct. Ordinary fields describe stored values,
`[T]` fields describe inline arrays, and `str` fields describe inline UTF-8 strings.
The macro creates a shared owner with
the same name. Fixed arrays `[T; N]` are single values, and explicit references
are stored references:

```rust
#[datarc::record]
struct Record {
    id: u64,
    text: str,
    values: [i32],
}

let record = Record::new(42, "Hello", [10, 20, 30]);
let shared = record.clone();
assert_eq!(*shared.id(), 42);
assert_eq!(record.text(), "Hello");
assert_eq!(record.values(), &[10, 20, 30]);
assert!(record.ptr_eq(&shared));
```

Constructors take owned values and exact-size iterables, such as arrays, vectors,
or ranges. String inputs accept `impl AsRef<str>`, such as `&str` or `String`;
their bytes are copied into the allocation. A `&str` field remains a stored
reference, not an inline string. Use `try_new` for fallible construction. Getters borrow the stored
values without allocating or changing the reference count. The last owner drops
the contents and frees the allocation. Struct documentation and visibility apply
to the owner; field documentation and visibility apply to the getters.

## Enums

Use `#[datarc::tagged]` on an enum of unit variants and participating records to
store an immutable discriminant in each record's allocation header. The macro
generates a pointer-sized owning handle (`Expr`), an owning enum (`ExprEnum`),
a borrowed enum (`ExprRef`), and a discriminant enum (`ExprTag`):

```rust
#[datarc::record(tag = ExprTag::Number)]
struct Number {
    value: i64,
}

#[datarc::record(tag = ExprTag::Add)]
struct Add {
    lhs: Expr,
    rhs: Expr,
}

#[datarc::tagged]
enum Expr {
    Zero,
    Number(Number),
    Add(Add),
}

let expr: Expr = Add::new(Number::new(20).into(), Number::new(22).into()).into();
assert_eq!(expr.tag(), ExprTag::Add);
match expr.as_enum() {
    ExprRef::Add(add) => assert_eq!(add.lhs().tag(), ExprTag::Number),
    ExprRef::Number(_) | ExprRef::Zero => unreachable!(),
}

let owned: ExprEnum = expr.into_enum();
let restored: Expr = owned.into();
let Ok(add) = Add::try_from(restored) else {
    unreachable!();
};
assert_eq!(add.rhs().tag(), ExprTag::Number);
```

Unit variants use permanently allocated static headers and never allocate.
Consuming conversions (`From`, `TryFrom`, `into_enum`) transfer ownership without
allocating or updating reference counts, and references returned from `as_enum`
can escape with the lifetime of the handle. Cloning and non-final drops operate
directly on the shared allocation header; only final destruction dispatches on
the tag.

Use `#[datarc::packed]` on an enum of up to 16 plain `#[datarc::record]` owners
to store a four-bit tag in the pointer instead, producing a pointer-sized
`ValuePacked` alongside the original enum:

```rust
#[datarc::record]
struct Text {
    bytes: [u8],
}

#[datarc::record]
struct Number {
    value: u64,
}

#[datarc::packed]
enum Value {
    Text(Text),
    Number(Number),
}

let packed = ValuePacked::from(Value::Number(Number::new(42)));
packed.with_enum(|value| match value {
    Value::Number(number) => assert_eq!(*number.value(), 42),
    Value::Text(_) => unreachable!(),
});

let restored: Value = packed.into();
assert!(matches!(restored, Value::Number(_)));
```

Packing and unpacking transfer ownership without allocating or updating
reference counts. `with_enum` inspects the value without changing counts.
Use `#[datarc::packed(packed = CustomName)]` to set the packed owner's name.

## Advanced usage

### Tagged enum options

Configure the discriminant width with `#[datarc::tagged(repr = u16)]` (`u8` by
default; `u8`, `u16`, `u32`, `u64`, and `usize` are supported) and customize
generated names with `owned = ...`, `borrowed = ...`, and `tag = ...`. Add
`#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]` after `#[datarc::tagged]`
to generate those traits on the handle, owning enum, and borrowed enum, and
`#[datarc(eq(ptr_eq))]` for pointer-equality shortcuts (requiring `PartialEq`
and `Eq` variants). Use `to_enum(&self)` to clone into the owning enum and
`ptr_eq(&self, other: &Self)` to compare allocations. Participating records use
natural alignment rather than `align(16)` and do not implement `PackedPointer`.

### Standard traits

Record owners always implement `Clone`, without requiring fields to be `Clone`.
Add `#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]` after
`#[datarc::record]` to request field-based implementations of those traits.
Custom trait implementations target the record owner and can use its getters.
Packed enum owners delegate standard traits to the original enum.

Use `ptr_eq(&self, other: &Self)` to check whether record owners share an
allocation. Separate allocations can contain equal values. Enable equality
shortcuts with `#[datarc(eq(ptr_eq))]`, `#[datarc(hash, eq(hash))]`, or
`#[datarc(hash, eq(ptr_eq, hash))]`. Matching pointers establish equality;
different cached hashes refute it. Remaining comparisons use field values.
Shortcuts require deriving `PartialEq`. The pointer check runs first and requires
field types to implement `Eq`. Ordering remains field-based.

### Mutable fields

Use `#[datarc(mut)]` on a field to generate a `name_mut(&mut self)` accessor.
It returns `&mut T` for a value, `&mut [T]` for an array, or `&mut str` for an
inline string. Mutable arrays and strings cannot change length. String mutation
must preserve UTF-8. Combine options
with `#[datarc(mut, len = u8)]` when needed.

```rust
#[datarc::record]
struct Buffer {
    #[datarc(mut)]
    label: str,
    #[datarc(mut, len = u8)]
    bytes: [u8],
}

let mut buffer = Buffer::new(String::from("data"), [1, 2, 3]);
let shared = buffer.clone();
buffer.label_mut().make_ascii_uppercase();
buffer.bytes_mut()[0] = 9;
assert_eq!(buffer.label(), "DATA");
assert_eq!(buffer.bytes(), &[9, 2, 3]);
assert_eq!(shared.bytes(), &[1, 2, 3]);
```

Mutable accessors require every stored value type and array element type to
implement `Clone`. Inline strings are copied as UTF-8 bytes.
Unique, non-static records mutate without copying. Shared or
static records first copy all fields into a new allocation; other owners keep
the original data. Owner cloning still shares storage. Mutable fields cannot
be combined with cached hashing (`#[datarc(hash)]`).

### Array and string lengths

Use `#[datarc(len = u8)]` on a `[T]` or `str` field to select a smaller stored
length type. The array element count or string byte length must fit in that type.

### Static storage

The unsafe `Record::new_static(alloc, fields...)` constructor creates an immortal
record using a caller-supplied allocator, an `FnOnce(Layout) -> *mut u8`. The
allocator must return unique, writable storage with the requested size and
alignment that remains valid for the rest of the process.

Static records use the same owner type, but cloning and dropping them skip
reference-count updates. Their contents and storage are never freed after
successful construction. This is a runtime constructor, not a `const fn`, and it
does not extend the lifetime of borrowed payloads.

### Cached hashes

Add `#[datarc(hash)]` to hash the fields once per allocation. Derive `Hash` to
use this cached value in the record's `Hash` implementation:

```rust
#[datarc::record]
#[derive(Hash)]
#[datarc(hash)]
struct Key {
    bytes: [u8],
}

let key = Key::new([1, 2, 3]);
assert_eq!(key.cached_hash(), key.clone().cached_hash());
```

The owner implements `Hash` by feeding the cached `u64` into the supplied hasher.
Construction uses `DefaultHasher` by default; select another with
`#[datarc(hash, hasher = MyHasher)]`, where `MyHasher: Hasher + Default`.
Hash-relevant data must remain unchanged: interior mutations do not refresh the
cache. With `eq(hash)`, hashing and equality must agree, and custom hashers must
produce consistent hashes across allocations. Matching hashes still require a
value comparison unless pointer equality establishes equality. Hash caching
alone does not enable equality shortcuts.
