# datarc

`datarc` provides pointer-sized, atomically reference-counted owners for records
and enums. Records store values, variable-length arrays, and strings in one
allocation. Tagged enums store the variant in the allocation header. Cloning
an owner shares its data without copying it.

## Records

Use `#[datarc::record]` on a named struct. Ordinary fields describe stored values,
`[T]` fields describe inline arrays, and `str` fields describe inline UTF-8 strings.
The macro creates a shared owner with the same name.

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

Constructors take owned values, exact-size iterables for arrays, and
`impl AsRef<str>` for strings. Fixed arrays `[T; N]` and references such as
`&str` are stored as ordinary values. Use `try_new` for fallible construction.
Getters borrow the stored values and inherit field visibility. The last owner
drops the contents and frees the allocation.

## Enums

Declare related records and enums at module scope. Use `#[datarc::tagged]` on
an enum of unit variants and records. Give each record its corresponding tag.
The macro generates a pointer-sized handle (`Expr`), an ordinary enum
(`ExprEnum`), and a discriminant (`ExprTag`).

```rust
#[datarc::record(tag = ExprTag::Number)]
struct Number {
    value: i64,
}

#[datarc::tagged]
enum Expr {
    Zero,
    Number(Number),
}

fn main() {
    let expr = Expr::from(Number::new(42));
    assert_eq!(expr.tag(), ExprTag::Number);

    let result = expr.with_enum(|value| match value {
        ExprEnum::Zero => 0,
        ExprEnum::Number(number) => *number.value(),
    });
    assert_eq!(result, 42);
}
```

`with_enum` borrows a temporary enum for the callback without allocating or
changing the reference count. To keep a reference for the lifetime of the
handle, use `<&Number>::try_from(&expr)`. A mismatch returns the actual tag.

## Advanced usage

### Tagged enums

Use `into_enum()` to transfer ownership to the ordinary enum, or `to_enum()`
to clone it. Convert back with `Expr::from(owned)`. Consuming conversions
transfer ownership without allocating or changing reference counts.
`Number::try_from(expr)` returns the original handle on a mismatch.
Unit variants such as `Expr::from(ExprEnum::Zero)` use static storage.

Configure the tag width with `#[datarc::tagged(repr = u16)]` (default `u8`,
also supports `u32`, `u64`, and `usize`). Use `owned = ...` and `tag = ...`
to name the generated enums. Standard derives apply to the handle and
ordinary enum. Use `ptr_eq` to compare allocations or enable
`#[datarc(eq(ptr_eq))]` on the handle when deriving `PartialEq` with `Eq`
payloads.

### Standard traits

Record owners always implement `Clone`, without requiring fields to be `Clone`.
Add `#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]` after
`#[datarc::record]` to request field-based implementations of those traits.
Custom trait implementations target the record owner and can use its getters.

Use `ptr_eq(&self, other: &Self)` to check whether record owners share an
allocation. Separate allocations can contain equal values. Enable equality
shortcuts with `#[datarc(eq(ptr_eq))]`, `#[datarc(hash, eq(hash))]`, or
`#[datarc(hash, eq(ptr_eq, hash))]`. Matching pointers establish equality.
Different cached hashes refute it. Remaining comparisons use field values.
Shortcuts require deriving `PartialEq`. The pointer check runs first and requires
field types to implement `Eq`. Ordering remains field-based.

### Mutable fields

Use `#[datarc(mut)]` on a field to generate a `name_mut(&mut self)` accessor.
It returns `&mut T` for a value, `&mut [T]` for an array, or `&mut str` for an
inline string. Mutable arrays and strings cannot change length. String mutation
must preserve UTF-8. Combine options with `#[datarc(mut, len = u8)]` when needed.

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
Unique, non-static records mutate without copying. Shared or static records
first copy all fields into a new allocation. Other owners keep the original
data. Owner cloning still shares storage. Mutable fields cannot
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
successful construction. This constructor runs at runtime and does not
extend the lifetime of borrowed payloads.

### Cached hashes

Add `#[datarc(hash)]` to hash the fields once per allocation. Derive `Hash` to
use this cached value in the record's `Hash` implementation.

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
Construction uses `DefaultHasher` by default. Select another with
`#[datarc(hash, hasher = MyHasher)]`, where `MyHasher: Hasher + Default`.
Hash-relevant data must remain unchanged. Interior mutations do not refresh the
cache. With `eq(hash)`, hashing and equality must agree, and custom hashers must
produce consistent hashes across allocations. Matching hashes still require a
value comparison unless pointer equality establishes equality. Hash caching
alone does not enable equality shortcuts.
