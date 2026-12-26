#![deny(unsafe_code)]

use std::collections::hash_map::DefaultHasher;

trait Family {
    type Member;
    const WIDTH: usize;
}

impl Family for () {
    type Member = u32;
    const WIDTH: usize = 2;
}

mod model {
    type Word = u16;

    #[datarc::record]
    pub(super) struct Row<T: super::Family> {
        pub(super) field: <T as super::Family>::Member,
        #[datarc(mut)]
        pub(in crate::model) bytes: [std::primitive::u8],
        pub(self) word: self::Word,
        fixed: [u8; <() as super::Family>::WIDTH],
    }

    impl<T: super::Family> Row<T> {
        pub(super) fn edit(&mut self)
        where
            T::Member: Clone,
        {
            self.bytes_mut()[0] = (*self.word() as u8) + self.fixed()[0];
        }
    }

    mod nested {
        #[datarc::record(tag = super::Kind::Number, hash, hasher = super::super::DefaultHasher)]
        pub(in super::super) struct Number {
            pub(in super::super) value: super::Word,
        }
    }

    #[datarc::tagged(tag = Kind, owned = Owned)]
    pub(super) enum Value {
        Number(self::nested::Number),
        Empty,
    }

    pub(crate) use nested::Number;
}

#[test]
fn relative_paths_and_restricted_visibility_survive_expansion() {
    let mut row = model::Row::<()>::new(7, [1], 2, [3, 4]);
    row.edit();
    assert_eq!(*row.field(), 7);
    let value = model::Value::from(model::Number::new(42));
    assert_eq!(value.tag(), model::Kind::Number);
    let model::Owned::Number(number) = value.into_enum() else {
        panic!()
    };
    assert_eq!(*number.value(), 42);
}

// In method syntax these traits can win over an inherent method that needs
// a different borrow or an extra dereference. None may run in generated code.
#[allow(dead_code)]
mod collisions {
    use datarc::__private::{Shared, Storage, TailInit};
    use std::mem::ManuallyDrop;

    #[datarc::record]
    struct Buffer {
        #[datarc(mut)]
        values: [u32],
    }

    #[datarc::record(hash, tag = self::ValueTag::Key)]
    struct Key {
        id: u32,
    }

    #[datarc::tagged]
    enum Value {
        Key(Key),
    }

    trait Intercept {
        fn is_unique(&self) -> bool {
            panic!("intercepted uniqueness check")
        }
        fn fill(&self, _: impl Iterator<Item = u32>, _: &str) -> Result<(), datarc::BuildError> {
            panic!("intercepted tail initialization")
        }
        fn id(&self) -> &u32 {
            panic!("intercepted unpublished record")
        }
        fn tag(&mut self) -> ValueTag {
            panic!("intercepted drop")
        }
        fn __datarc_enum(&self) -> ValueEnum {
            panic!("intercepted ownership transfer")
        }
    }

    impl<T: Storage> Intercept for Shared<T> {}
    impl Intercept for TailInit<u32> {}
    impl Intercept for ManuallyDrop<Key> {}
    impl Intercept for Value {}
    impl Intercept for ManuallyDrop<Value> {}

    #[test]
    fn local_traits_cannot_intercept_ownership_operations() {
        let mut buffer = Buffer::new([1, 2]);
        let shared = buffer.clone();
        buffer.values_mut()[0] = 3;
        assert_eq!(shared.values(), &[1, 2]);
        let value = Value::from(Key::new(7));
        let ValueEnum::Key(key) = value.clone().into_enum();
        assert_eq!(*key.id(), 7);
        drop(key);
        drop(value);
    }
}

mod primitive_names {
    // A user's field type can shadow a primitive. Internal length and tag
    // widths and byte offsets must still use the primitives named by the options.
    #[allow(non_camel_case_types)]
    type u8 = u16;

    #[datarc::record(tag = ValueTag::Text)]
    struct Text {
        code: u8,
        #[datarc(len = u8)]
        text: str,
    }

    #[datarc::tagged]
    enum Value {
        Text(Text),
    }

    #[test]
    fn imported_names_do_not_change_storage_or_tag_widths() {
        assert!(matches!(
            Text::try_new(300, "x".repeat(256)),
            Err(datarc::BuildError::LengthOverflow {
                length_type: "u8",
                ..
            })
        ));
        let text = Text::new(300, "abc");
        assert_eq!(*text.code(), 300);
        assert_eq!(text.text(), "abc");
        let tag: std::primitive::u8 = Value::from(text).tag().into();
        assert_eq!(tag, 0);
    }
}
