# datarc

`datarc` generates pointer-sized, atomically reference-counted owners for Rust
records and enums. Use `#[datarc::record]` to store values, variable-length
arrays, and strings in one allocation. Use `#[datarc::tagged]` to group records
into an enum. Cloning either kind of owner shares the allocation.

## Records

Apply `#[datarc::record]` to a struct with named fields. Pass the fields to
`new` in declaration order and read them through methods of the same name.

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

**Generated API.** `Record` becomes the shared owner. Its safe constructors
and accessors have these signatures.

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

For `str`, the constructor copies the UTF-8 bytes into the record. For `[T]`,
it moves elements from an exact-size iterator. Other fields, including
`&str` and `[T; N]`, are stored as declared. Getters inherit field visibility.

`try_new` reports invalid lengths, allocation layout overflow, or an iterator
yielding the wrong number of elements. `new` panics on these errors.
`Clone` works even when the fields don't implement it. The last owner drops
the contents and frees the allocation.

## Enums

Declare related records and enums at module scope. `#[datarc::tagged]` accepts
unit variants and variants that hold a single record. Each payload type must
be distinct. For `Literal(Number)` in `Expr`, give the `Number` record the
generated tag `ExprTag::Literal`.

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

**Generated API.** Store and clone the handle (`Expr`), match on the owning
enum (`ExprEnum`), or inspect just the variant (`ExprTag`).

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

`with_enum` borrows a temporary enum for the callback without allocating or
changing the reference count. Use `to_enum()` to keep an owning copy, or
`into_enum()` to transfer ownership. Convert back with `Expr::from(owned)`.
Unit variants such as `Expr::from(ExprEnum::Zero)` use static storage.

To borrow a record for the lifetime of the handle, use
`<&Number>::try_from(&expr)`. A mismatch returns the actual `ExprTag`.
The consuming form, `Number::try_from(expr)`, returns the original `Expr`
on a mismatch.

## Advanced usage

Pass options directly to `#[datarc::record(...)]` or `#[datarc::tagged(...)]`,
or put them in a separate `#[datarc(...)]` below the macro. Field options
go on the field itself.

### Standard traits

Place `#[derive(...)]` after the macro. Record comparisons use field values.
Use `ptr_eq` to check whether two owners share an allocation.

```rust
#[datarc::record]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Point { x: i32, y: i32 }

let a = Point::new(1, 2);
let b = Point::new(1, 2);
assert_eq!(a, b);
assert!(!a.ptr_eq(&b));
```

The same derives on a tagged enum apply to both the handle and the owning
enum. Custom trait implementations can use the generated getters.

### Mutable fields

`#[datarc(mut)]` adds a `field_mut(&mut self)` accessor returning `&mut T`,
`&mut [T]`, or `&mut str`. Arrays and strings keep their original length.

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

Unique, non-static records change in place. Mutable access to a shared or
static record first copies all fields into a new allocation. Every stored
value and array element type must implement `Clone`. Mutable fields are
incompatible with cached hashes.

### Array and string lengths

`len` sets the unsigned type used to store an array's element count or a
string's byte length. The default is `usize`.

```rust
#[datarc::record]
struct Label {
    #[datarc(len = u8)]
    text: str,
}

assert!(Label::try_new("é".repeat(127)).is_ok());  // 254 bytes
assert!(Label::try_new("é".repeat(128)).is_err()); // 256 bytes
```

### Cached hashes

`hash` computes a `u64` once per allocation and exposes it through
`cached_hash()`. Deriving `Hash` feeds that value into the caller's hasher.

```rust
#[datarc::record(hash, hasher = std::hash::DefaultHasher)]
#[derive(Hash)]
struct Key { bytes: [u8] }

let key = Key::new([1, 2, 3]);
assert_eq!(key.cached_hash(), key.clone().cached_hash());
```

Omit `hasher` to use `DefaultHasher`, or supply any `Hasher + Default`.
Keep hash-relevant data unchanged. Interior mutations leave the cache stale.

### Equality shortcuts

When deriving `PartialEq`, use `eq(ptr_eq)` to accept matching pointers,
`eq(hash)` to reject different cached hashes, or combine both checks.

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

The pointer check runs first and requires `Eq` fields. The hash check requires
`hash` and consistent hashes for equal values across allocations. Remaining
comparisons use field values. Tagged handles support only `eq(ptr_eq)` and
require `Eq` payloads for that shortcut.

### Customizing tagged enums

Use `owned` and `tag` to name the generated enums. `repr` selects the tag
width from `u8` (default), `u16`, `u32`, `u64`, or `usize`.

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
Pass an allocator of type `impl FnOnce(std::alloc::Layout) -> *mut u8`
before the usual constructor arguments.

```rust
#[datarc::record]
struct Keyword { text: str }

// SAFETY: The allocation matches the requested layout and is reserved forever.
let keyword = unsafe {
    Keyword::new_static(|layout| std::alloc::alloc(layout), "if")
};
assert_eq!(keyword.text(), "if");
```

The allocator must provide unique, writable storage of the requested size
and alignment. After successful construction, never free, reuse, or externally
modify that storage. Cloning and dropping skip reference-count updates.
The contents live for the rest of the process. Borrowed fields retain their
original lifetimes.
