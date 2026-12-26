# datarc

`datarc` provides pointer-sized, atomically reference-counted owners for records
and enums. `#[datarc::record]` stores values, variable-length arrays, and
strings in one allocation. `#[datarc::tagged]` groups records and unit
variants into an enum. Cloning an owner shares its allocation.

## Records

`#[datarc::record]` turns a struct with named fields into a shared owner
with the same name. The generated `new` constructor takes one argument per
field in declaration order. Each getter borrows its field and has the same
name and visibility.

```rust
#[datarc::record]
struct Record {
    id: u64,
    text: str,
    values: [i32],
}

let record = Record::new(42, "Hello", [10, 20, 30]);
let shared = record.clone();
assert!(record.ptr_eq(&shared));
assert_eq!(*shared.id(), 42);
assert_eq!(record.text(), "Hello");
assert_eq!(record.values(), &[10, 20, 30]);
```

**Generated API for `Record`**

```rust,ignore
impl Record {
    fn new(
        id: u64,
        text: impl AsRef<str>,
        values: impl IntoIterator<Item = i32, IntoIter: ExactSizeIterator>,
    ) -> Self;

    fn try_new(
        id: u64,
        text: impl AsRef<str>,
        values: impl IntoIterator<Item = i32, IntoIter: ExactSizeIterator>,
    ) -> Result<Self, datarc::BuildError>;

    fn id(&self) -> &u64;
    fn text(&self) -> &str;
    fn values(&self) -> &[i32];
    fn ptr_eq(&self, other: &Self) -> bool;
}
```

The constructor copies UTF-8 bytes for `str` fields and moves elements from
exact-size iterators for `[T]` fields. Other fields, including `&str` and
`[T; N]`, keep their declared types.

`try_new` returns a `datarc::BuildError` if a field length or allocation size
overflows or an iterator yields the wrong number of elements. `new` panics
on these errors.

The owner implements `Clone` even if its fields don't. `ptr_eq` checks whether
two owners share an allocation. Dropping the last owner frees the allocation
unless the record uses [static storage](#static-storage) or its owner count
has reached `u32::MAX`. At that limit, the allocation becomes permanent.
Dropping all owners leaves the record and its fields intact.

## Enums

`#[datarc::tagged]` accepts unit variants and tuple variants that hold a
single record. Each record type can appear in only one variant. The enum
and its records must be declared at module scope.

For `enum Expr`, the macro generates a pointer-sized handle (`Expr`), an
owning enum for pattern matching (`ExprEnum`), and a tag enum that identifies
the variant (`ExprTag`). Each record's `tag` names its variant in `ExprTag`.

```rust
#[datarc::record(tag = ExprTag::Literal)]
struct Number {
    value: i64,
}

#[datarc::tagged]
enum Expr {
    Zero,
    Literal(Number),
}

fn main() {
    let expr = Expr::from(Number::new(42));
    assert_eq!(expr.tag(), ExprTag::Literal);

    let result = expr.with_enum(|value| match value {
        ExprEnum::Zero => 0,
        ExprEnum::Literal(number) => *number.value(),
    });
    assert_eq!(result, 42);
}
```

**Generated API for `Expr`**

```rust,ignore
struct Expr { /* private fields */ }
enum ExprEnum { Zero, Literal(Number) }
enum ExprTag { Zero, Literal }

impl Expr {
    fn tag(&self) -> ExprTag;
    fn with_enum<R>(&self, f: impl FnOnce(&ExprEnum) -> R) -> R;
    fn to_enum(&self) -> ExprEnum;
    fn into_enum(self) -> ExprEnum;
    fn ptr_eq(&self, other: &Self) -> bool;
}

impl ExprEnum {
    fn tag(&self) -> ExprTag;
}
```

`expr.with_enum(f)` passes a temporary `&ExprEnum` to `f` without allocating
or changing the reference count. `expr.to_enum()` returns an `ExprEnum` that
shares ownership with `expr`, while `expr.into_enum()` consumes the handle and
transfers ownership. `Expr::from(owned)` converts the enum back to a handle.
Unit variants like `Expr::from(ExprEnum::Zero)` use static storage.

`<&Number>::try_from(&expr)` borrows the record or returns the actual tag
in `Err`. `Number::try_from(expr)` takes ownership or returns the original
handle in `Err`.

## Advanced usage

Both `#[datarc::record]` and `#[datarc::tagged]` accept options as macro
arguments or in a separate `#[datarc(...)]` attribute below the macro.
Field options belong in a `#[datarc(...)]` attribute on the field.

### Standard traits

The `#[derive(...)]` attribute follows the macro. On a record, derived
`PartialEq` compares field values, so two separately allocated records can
be equal. On a tagged enum, the derives apply to both the handle and the
owning enum.

```rust
#[datarc::record]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Point { x: i32, y: i32 }

let a = Point::new(1, 2);
let b = Point::new(1, 2);
assert_eq!(a, b);
assert!(!a.ptr_eq(&b));
```

Custom trait implementations on the record owner can read fields through
the generated getters.

### Array and string lengths

`len` sets the unsigned type used to store an array's element count or a
string's byte length. The default is `usize`. With `len = u8`, a string
can hold up to 255 bytes.

```rust
#[datarc::record]
struct Label {
    #[datarc(len = u8)]
    text: str,
}

assert!(Label::try_new("é".repeat(127)).is_ok());  // 254 bytes
assert!(Label::try_new("é".repeat(128)).is_err()); // 256 bytes
```

### Mutable fields

`#[datarc(mut)]` adds a mutable getter with the suffix `_mut`. It returns
`&mut T`, `&mut [T]`, or `&mut str`. Arrays and strings keep their length.

If the record is shared or [static](#static-storage), the getter first
copies all fields into a new allocation. Otherwise you can edit the record
in place. To support copying, every stored value and array element type
must implement `Clone`, even for fields without `mut`.

```rust
#[datarc::record]
struct Buffer {
    #[datarc(mut)]
    label: str,
    #[datarc(mut, len = u8)]
    bytes: [u8],
}

let mut buffer = Buffer::new("data", [1, 2, 3]);
let shared = buffer.clone();
buffer.label_mut().make_ascii_uppercase();
buffer.bytes_mut()[0] = 9;
assert_eq!(buffer.label(), "DATA");
assert_eq!(buffer.bytes(), &[9, 2, 3]);
assert_eq!(shared.label(), "data");
assert_eq!(shared.bytes(), &[1, 2, 3]);
```

Mutable fields are incompatible with [cached hashes](#cached-hashes).

### Cached hashes

With `hash`, the constructor hashes the fields once and `cached_hash()`
returns the resulting `u64`. Deriving `Hash` feeds that value into the
caller's hasher. Interior mutations leave the cache stale, so the data
that determines the hash must stay unchanged.

```rust
#[datarc::record(hash, hasher = std::hash::DefaultHasher)]
#[derive(Hash)]
struct Key { bytes: [u8] }

let key = Key::new([1, 2, 3]);
assert_eq!(key.cached_hash(), key.clone().cached_hash());
```

The `hasher` option defaults to `std::hash::DefaultHasher` and accepts any
type that implements `Hasher + Default`.

### Equality shortcuts

Derived `PartialEq` can check pointers and cached hashes before comparing
fields. You can enable either check or both.

- `eq(ptr_eq)` treats owners of the same allocation as equal. All fields
  must implement `Eq`.
- `eq(hash)` treats records with different [cached hashes](#cached-hashes)
  as unequal. It requires `hash`, and equal records must have the same hash
  across allocations.

With both checks enabled, `PartialEq` checks pointers first. If neither
check decides the result, it compares field values.

```rust
#[datarc::record]
#[derive(PartialEq, Eq)]
#[datarc(hash, eq(ptr_eq, hash))]
struct Symbol { name: str }

let symbol = Symbol::new("x");
assert!(symbol == symbol.clone());
assert!(symbol == Symbol::new("x"));
assert!(symbol != Symbol::new("y"));
```

Tagged handles support only `eq(ptr_eq)`, which requires `Eq` payloads.

### Customizing tagged enums

`owned` names the owning enum and `tag` names the tag enum. `repr` sets the
tag's integer type to `u8` (default), `u16`, `u32`, `u64`, or `usize`.

```rust
#[datarc::tagged(owned = StateValue, tag = StateKind, repr = u16)]
#[derive(PartialEq, Eq)]
#[datarc(eq(ptr_eq))]
enum State { Ready, Busy }

let state = State::from(StateValue::Ready);
let kind: StateKind = state.tag();
let code = u16::from(kind);
assert_eq!(StateKind::try_from(code), Ok(StateKind::Ready));
assert!(state == state.clone());
```

### Static storage

The unsafe constructor `new_static` creates a permanent record at runtime.
Cloning and dropping it skip reference-count updates. Borrowed fields
retain their original lifetimes.

The first argument is an allocator of type
`impl FnOnce(std::alloc::Layout) -> *mut u8`. The remaining arguments match
`new`. The allocator must provide unique, writable storage of the requested
size and alignment. After construction succeeds, you must never free, reuse,
or externally modify that storage.

```rust
#[datarc::record]
struct Keyword { text: str }

// SAFETY: The allocation matches the requested layout and is reserved forever.
let keyword = unsafe {
    Keyword::new_static(|layout| std::alloc::alloc(layout), "if")
};
assert_eq!(keyword.text(), "if");
```
