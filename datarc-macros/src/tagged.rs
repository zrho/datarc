use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};
use syn::{
    punctuated::Punctuated, spanned::Spanned, Fields, GenericParam, Ident, ItemEnum, Lifetime,
    LifetimeParam, Path, Token, Type,
};

struct VariantSpec<'a> {
    ident: &'a Ident,
    attrs: Vec<syn::Attribute>,
    record_ty: Option<&'a Type>,
    index: usize,
}

fn repr_max_variants(repr: &Ident) -> Option<usize> {
    if repr == "u8" {
        Some(usize::from(u8::MAX) + 1)
    } else if repr == "u16" {
        Some(usize::from(u16::MAX) + 1)
    } else if repr == "u32" {
        u32::MAX.try_into().ok().and_then(|n: usize| n.checked_add(1))
    } else {
        None
    }
}

fn parse_derives(attrs: &[syn::Attribute], derives: &mut Vec<String>) -> syn::Result<Vec<syn::Attribute>> {
    let mut kept = Vec::new();
    for attr in attrs {
        if attr.path().is_ident("datarc") {
            continue;
        }
        if attr.path().is_ident("derive") {
            for path in attr.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)? {
                let name = path.segments.last().unwrap().ident.to_string();
                if ![
                    "Clone",
                    "Debug",
                    "PartialEq",
                    "Eq",
                    "PartialOrd",
                    "Ord",
                    "Hash",
                ]
                .contains(&name.as_str())
                    || (path.segments.len() > 1
                        && !["std", "core"]
                            .iter()
                            .any(|root| path.segments[0].ident == *root))
                {
                    return Err(syn::Error::new(
                        path.span(),
                        "unsupported tagged enum derive; supported traits are Clone, Debug, PartialEq, Eq, PartialOrd, Ord, and Hash",
                    ));
                }
                if derives.contains(&name) {
                    return Err(syn::Error::new(
                        path.span(),
                        "specify each derive only once",
                    ));
                }
                derives.push(name);
            }
        } else {
            super::check_attr(attr)?;
            kept.push(attr.clone());
        }
    }
    Ok(kept)
}

pub(super) fn expand(args: TokenStream, item: ItemEnum) -> syn::Result<TokenStream> {
    let mut option_attrs = Vec::new();
    if !args.is_empty() {
        option_attrs.push(syn::parse_quote!(#[datarc(#args)]));
    }
    for attr in &item.attrs {
        if attr.path().is_ident("datarc") {
            option_attrs.push(attr.clone());
        }
    }

    let mut repr_ty: Option<Ident> = None;
    let mut owned_name: Option<Ident> = None;
    let mut borrowed_name: Option<Ident> = None;
    let mut tag_name: Option<Ident> = None;
    let mut ptr_eq_shortcut = false;

    for attr in option_attrs {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("repr") {
                if repr_ty.is_some() {
                    return Err(meta.error("specify `repr` only once"));
                }
                let ty: Type = meta.value()?.parse()?;
                let mut unwrapped = &ty;
                loop {
                    unwrapped = match unwrapped {
                        Type::Paren(t) => &t.elem,
                        Type::Group(t) => &t.elem,
                        _ => break,
                    };
                }
                let ident = match unwrapped {
                    Type::Path(path)
                        if path.qself.is_none()
                            && path.path.segments.len() == 1
                            && path.path.segments[0].arguments.is_empty() =>
                    {
                        let ident = &path.path.segments[0].ident;
                        if ["u8", "u16", "u32", "u64", "usize"]
                            .iter()
                            .any(|name| ident == name)
                        {
                            Some(ident.clone())
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                let Some(ident) = ident else {
                    return Err(syn::Error::new(
                        ty.span(),
                        "discriminant repr must be u8, u16, u32, u64, or usize",
                    ));
                };
                repr_ty = Some(ident);
            } else if meta.path.is_ident("owned") {
                if owned_name.is_some() {
                    return Err(meta.error("specify `owned` only once"));
                }
                owned_name = Some(meta.value()?.parse::<Ident>()?);
            } else if meta.path.is_ident("borrowed") {
                if borrowed_name.is_some() {
                    return Err(meta.error("specify `borrowed` only once"));
                }
                borrowed_name = Some(meta.value()?.parse::<Ident>()?);
            } else if meta.path.is_ident("tag") {
                if tag_name.is_some() {
                    return Err(meta.error("specify `tag` only once"));
                }
                tag_name = Some(meta.value()?.parse::<Ident>()?);
            } else if meta.path.is_ident("eq") {
                meta.parse_nested_meta(|option| {
                    if option.path.is_ident("ptr_eq") {
                        if ptr_eq_shortcut {
                            return Err(option.error("specify `ptr_eq` only once"));
                        }
                        ptr_eq_shortcut = true;
                        Ok(())
                    } else {
                        Err(option.error("expected `ptr_eq`"))
                    }
                })?;
            } else {
                return Err(meta.error(
                    "expected `repr = <unsigned integer type>`, `owned = Ident`, `borrowed = Ident`, `tag = Ident`, or `eq(ptr_eq)`",
                ));
            }
            Ok(())
        })?;
    }

    let mut derives = Vec::new();
    let item_attrs = parse_derives(&item.attrs, &mut derives)?;
    if ptr_eq_shortcut && !derives.iter().any(|d| d == "PartialEq") {
        return Err(syn::Error::new(
            item.ident.span(),
            "`eq(ptr_eq)` requires deriving PartialEq",
        ));
    }

    let name = &item.ident;
    let vis = &item.vis;
    let repr_ty = repr_ty.unwrap_or_else(|| format_ident!("u8"));
    let owned_name = owned_name.unwrap_or_else(|| format_ident!("{name}Enum"));
    let borrowed_name = borrowed_name.unwrap_or_else(|| format_ident!("{name}Ref"));
    let tag_name = tag_name.unwrap_or_else(|| format_ident!("{name}Tag"));

    let generated_names = [
        ("handle", name),
        ("owned", &owned_name),
        ("borrowed", &borrowed_name),
        ("tag", &tag_name),
    ];
    for i in 0..generated_names.len() {
        for j in (i + 1)..generated_names.len() {
            if generated_names[i].1 == generated_names[j].1 {
                return Err(syn::Error::new(
                    generated_names[j].1.span(),
                    format!(
                        "{} and {} types must have different names",
                        generated_names[i].0, generated_names[j].0
                    ),
                ));
            }
        }
    }

    if item.variants.is_empty() {
        return Err(syn::Error::new(
            item.span(),
            "tagged requires at least one variant",
        ));
    }
    if let Some(max) = repr_max_variants(&repr_ty) {
        if item.variants.len() > max {
            return Err(syn::Error::new(
                item.span(),
                format!(
                    "tagged enum has {} variants, exceeding the {} capacity of `{repr_ty}`",
                    item.variants.len(),
                    max
                ),
            ));
        }
    }

    // `Self` would change its meaning across the generated handle and enum types.
    struct FindSelf(Option<proc_macro2::Span>);
    impl<'ast> syn::visit::Visit<'ast> for FindSelf {
        fn visit_ident(&mut self, ident: &'ast Ident) {
            if ident == "Self" {
                self.0 = Some(ident.span());
            }
        }
    }
    let mut finder = FindSelf(None);
    syn::visit::Visit::visit_generics(&mut finder, &item.generics);

    let type_param_idents: Vec<&Ident> = item
        .generics
        .type_params()
        .map(|p| &p.ident)
        .collect();

    let mut variants = Vec::with_capacity(item.variants.len());
    let mut seen_record_types: Vec<String> = Vec::new();

    for (index, variant) in item.variants.iter().enumerate() {
        if let Some((_, disc)) = &variant.discriminant {
            return Err(syn::Error::new(
                disc.span(),
                "explicit variant discriminants are not supported by tagged",
            ));
        }
        let mut kept_variant_attrs = Vec::new();
        for attr in &variant.attrs {
            if attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr") {
                return Err(syn::Error::new(
                    attr.span(),
                    "conditional variants and fields are not supported by tagged",
                ));
            }
            super::check_attr(attr)?;
            kept_variant_attrs.push(attr.clone());
        }
        for field in variant.fields.iter() {
            for attr in &field.attrs {
                if attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr") {
                    return Err(syn::Error::new(
                        attr.span(),
                        "conditional variants and fields are not supported by tagged",
                    ));
                }
                super::check_attr(attr)?;
            }
        }
        let record_ty = match &variant.fields {
            Fields::Unit => None,
            Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
                let ty = &fields.unnamed[0].ty;
                syn::visit::Visit::visit_type(&mut finder, ty);
                if let Type::Path(path) = ty {
                    if path.qself.is_none()
                        && path.path.segments.len() == 1
                        && path.path.segments[0].arguments.is_empty()
                        && type_param_idents.contains(&&path.path.segments[0].ident)
                    {
                        return Err(syn::Error::new(
                            ty.span(),
                            "tagged variant payload must be a concrete record type, not a bare type parameter",
                        ));
                    }
                }
                let key = quote!(#ty).to_string();
                if seen_record_types.contains(&key) {
                    return Err(syn::Error::new(
                        ty.span(),
                        "each record variant in a tagged enum must use a distinct record type",
                    ));
                }
                seen_record_types.push(key);
                Some(ty)
            }
            _ => {
                return Err(syn::Error::new(
                    variant.span(),
                    "tagged requires unit variants or single-item tuple variants",
                ));
            }
        };
        variants.push(VariantSpec {
            ident: &variant.ident,
            attrs: kept_variant_attrs,
            record_ty,
            index,
        });
    }

    if let Some(span) = finder.0 {
        return Err(syn::Error::new(
            span,
            "use the enum's name instead of `Self` in its declaration",
        ));
    }

    let runtime = super::runtime_path();

    // Generics setup for handle, owned enum, and borrowed enum.
    let owned_generics = item.generics.clone();
    let (owned_imp, owned_args, owned_bounds) = owned_generics.split_for_impl();

    let mut handle_generics = item.generics.clone();
    for v in &variants {
        if let Some(ty) = v.record_ty {
            handle_generics
                .make_where_clause()
                .predicates
                .push(syn::parse_quote!(#ty: #runtime::TaggedRecord<Tag = #tag_name>));
        }
    }
    let (handle_imp, handle_args, handle_bounds) = handle_generics.split_for_impl();

    let ref_lifetime = if item.generics.lifetimes().any(|l| l.lifetime.ident == "a") {
        super::traits::fresh_lifetime(&item.generics, "__datarc_ref")
    } else {
        Lifetime::new("'a", proc_macro2::Span::call_site())
    };

    let mut borrowed_generics = item.generics.clone();
    borrowed_generics
        .params
        .insert(0, GenericParam::Lifetime(LifetimeParam::new(ref_lifetime.clone())));
    let (borrowed_imp, borrowed_args, borrowed_bounds) = borrowed_generics.split_for_impl();

    let mut borrowed_handle_generics = handle_generics.clone();
    borrowed_handle_generics
        .params
        .insert(0, GenericParam::Lifetime(LifetimeParam::new(ref_lifetime.clone())));
    let (borrowed_handle_imp, _, borrowed_handle_bounds) = borrowed_handle_generics.split_for_impl();

    let user_generic_args: Vec<TokenStream> = item
        .generics
        .params
        .iter()
        .map(|param| match param {
            GenericParam::Lifetime(lt) => {
                let ident = &lt.lifetime;
                quote!(#ident)
            }
            GenericParam::Type(ty) => {
                let ident = &ty.ident;
                quote!(#ident)
            }
            GenericParam::Const(c) => {
                let ident = &c.ident;
                quote!(#ident)
            }
        })
        .collect();
    let as_enum_args = if user_generic_args.is_empty() {
        quote!(<'_>)
    } else {
        quote!(<'_, #(#user_generic_args),*>)
    };

    // Discriminant enum + unit static storage.
    let tag_variant_decls = variants.iter().map(|v| {
        let ident = v.ident;
        let attrs = &v.attrs;
        let idx = Literal::usize_unsuffixed(v.index);
        quote!(#(#attrs)* #ident = #idx)
    });
    let try_from_repr_arms = variants.iter().map(|v| {
        let ident = v.ident;
        let idx = Literal::usize_unsuffixed(v.index);
        quote!(#idx => ::std::result::Result::Ok(Self::#ident))
    });

    let unit_variants: Vec<&VariantSpec<'_>> = variants
        .iter()
        .filter(|v| v.record_ty.is_none())
        .collect();
    let record_variants: Vec<&VariantSpec<'_>> = variants
        .iter()
        .filter(|v| v.record_ty.is_some())
        .collect();

    let unit_ptr_impl = if unit_variants.is_empty() {
        TokenStream::new()
    } else {
        let static_decls = unit_variants.iter().map(|v| {
            let static_ident = format_ident!("__DATARC_UNIT_{}", v.index);
            let variant_ident = v.ident;
            quote! {
                static #static_ident: #runtime::__private::TaggedHeader<#tag_name> =
                    #runtime::__private::TaggedHeader::new_static(#tag_name::#variant_ident);
            }
        });
        let match_arms = unit_variants.iter().map(|v| {
            let static_ident = format_ident!("__DATARC_UNIT_{}", v.index);
            let variant_ident = v.ident;
            quote! {
                #tag_name::#variant_ident => ::std::ptr::NonNull::from(&#static_ident).cast(),
            }
        });
        quote! {
            #[allow(deprecated)]
            impl #tag_name {
                #[doc(hidden)]
                #[inline]
                fn __datarc_unit_ptr(self) -> ::std::ptr::NonNull<()> {
                    #(#static_decls)*
                    match self {
                        #(#match_arms)*
                        _ => ::std::unreachable!("not a unit variant"),
                    }
                }
            }
        }
    };

    // Owned and borrowed enum declarations.
    let owned_variant_decls = variants.iter().map(|v| {
        let ident = v.ident;
        let attrs = &v.attrs;
        match v.record_ty {
            Some(ty) => quote!(#(#attrs)* #ident(#ty)),
            None => quote!(#(#attrs)* #ident),
        }
    });
    let borrowed_variant_decls = variants.iter().map(|v| {
        let ident = v.ident;
        let attrs = &v.attrs;
        match v.record_ty {
            Some(ty) => quote!(#(#attrs)* #ident(&#ref_lifetime #ty)),
            None => quote!(#(#attrs)* #ident),
        }
    });

    // Owned/borrowed enum helper arms.
    let owned_tag_arms = variants.iter().map(|v| {
        let ident = v.ident;
        if v.record_ty.is_some() {
            quote!(Self::#ident(_) => #tag_name::#ident)
        } else {
            quote!(Self::#ident => #tag_name::#ident)
        }
    });
    let owned_as_enum_arms = variants.iter().map(|v| {
        let ident = v.ident;
        if v.record_ty.is_some() {
            quote!(Self::#ident(__value) => #borrowed_name::#ident(__value))
        } else {
            quote!(Self::#ident => #borrowed_name::#ident)
        }
    });
    let owned_clone_arms = variants.iter().map(|v| {
        let ident = v.ident;
        if let Some(ty) = v.record_ty {
            quote!(Self::#ident(__value) => Self::#ident(<#ty as ::std::clone::Clone>::clone(__value)))
        } else {
            quote!(Self::#ident => Self::#ident)
        }
    });
    let borrowed_tag_arms = variants.iter().map(|v| {
        let ident = v.ident;
        if v.record_ty.is_some() {
            quote!(Self::#ident(_) => #tag_name::#ident)
        } else {
            quote!(Self::#ident => #tag_name::#ident)
        }
    });

    // Handle assertions, methods, and drop dispatch.
    let tag_asserts = record_variants.iter().map(|v| {
        let ident = v.ident;
        let ty = v.record_ty.unwrap();
        quote! {
            ::std::assert!(
                (<#ty as #runtime::TaggedRecord>::TAG as #repr_ty)
                    == (#tag_name::#ident as #repr_ty),
                "tagged record discriminant does not match enum variant",
            );
        }
    });
    let top_level_tag_assert = item.generics.params.is_empty().then(|| {
        quote! {
            const _: () = <#name>::__DATARC_ASSERT_TAGS;
        }
    });

    let as_enum_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #tag_name::#ident => #borrowed_name::#ident(
                    // SAFETY: self is #[repr(transparent)] over NonNull<()>, the
                    // verified tag proves the pointer belongs to #ty, and
                    // TaggedRecord guarantees #ty has the exact same transparent
                    // NonNull representation.
                    unsafe { &*(self as *const Self).cast::<#ty>() }
                )
            },
            None => quote!(#tag_name::#ident => #borrowed_name::#ident),
        }
    });

    let into_enum_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #tag_name::#ident => #owned_name::#ident(
                    // SAFETY: the handle is disarmed and transfers its ownership unit.
                    unsafe { <#ty as #runtime::TaggedRecord>::from_raw(__ptr) }
                )
            },
            None => quote!(#tag_name::#ident => #owned_name::#ident),
        }
    });

    let to_enum_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #borrowed_name::#ident(__value) => #owned_name::#ident(
                    <#ty as ::std::clone::Clone>::clone(__value)
                )
            },
            None => quote!(#borrowed_name::#ident => #owned_name::#ident),
        }
    });

    let drop_cold_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #tag_name::#ident => {
                    // SAFETY: refcount reached zero with Acquire synchronization,
                    // and the verified tag selects the concrete record storage.
                    unsafe { <#ty as #runtime::TaggedRecord>::drop_last(self.__ptr.get()) };
                }
            },
            None => quote! {
                #tag_name::#ident => ::std::unreachable!("unit variants are static and never drop"),
            },
        }
    });

    // From<Owned> and From<&Owned> and From<Borrowed> for Handle.
    let from_owned_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #owned_name::#ident(__value) => <#ty as #runtime::TaggedRecord>::into_raw(__value)
            },
            None => quote! {
                #owned_name::#ident => #tag_name::#ident.__datarc_unit_ptr()
            },
        }
    });
    let from_borrowed_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #borrowed_name::#ident(__value) => <#ty as #runtime::TaggedRecord>::into_raw(
                    <#ty as ::std::clone::Clone>::clone(__value)
                )
            },
            None => quote! {
                #borrowed_name::#ident => #tag_name::#ident.__datarc_unit_ptr()
            },
        }
    });
    let from_borrowed_to_owned_arms = variants.iter().map(|v| {
        let ident = v.ident;
        match v.record_ty {
            Some(ty) => quote! {
                #borrowed_name::#ident(__value) => #owned_name::#ident(
                    <#ty as ::std::clone::Clone>::clone(__value)
                )
            },
            None => quote!(#borrowed_name::#ident => #owned_name::#ident),
        }
    });

    // Per-variant From / TryFrom impls.
    let variant_conversions = record_variants.iter().map(|v| {
        let ident = v.ident;
        let ty = v.record_ty.unwrap();
        quote! {
            #[allow(deprecated)]
            impl #handle_imp ::std::convert::From<#ty> for #name #handle_args #handle_bounds {
                #[inline]
                fn from(__value: #ty) -> Self {
                    let () = Self::__DATARC_ASSERT_TAGS;
                    Self {
                        // SAFETY: PhantomData<#owned_name> enforces Send/Sync bounds.
                        __ptr: unsafe {
                            #runtime::__private::TaggedPtr::new(
                                <#ty as #runtime::TaggedRecord>::into_raw(__value)
                            )
                        },
                        __marker: ::std::marker::PhantomData,
                    }
                }
            }

            #[allow(deprecated)]
            impl #handle_imp ::std::convert::From<&#ty> for #name #handle_args #handle_bounds {
                #[inline]
                fn from(__value: &#ty) -> Self {
                    Self::from(<#ty as ::std::clone::Clone>::clone(__value))
                }
            }

            #[allow(deprecated)]
            impl #handle_imp ::std::convert::TryFrom<#name #handle_args> for #ty #handle_bounds {
                type Error = #name #handle_args;

                #[inline]
                fn try_from(__value: #name #handle_args) -> ::std::result::Result<Self, Self::Error> {
                    if __value.tag() == #tag_name::#ident {
                        let __this = ::std::mem::ManuallyDrop::new(__value);
                        // SAFETY: tag verified #ty; handle is disarmed and transfers ownership.
                        ::std::result::Result::Ok(unsafe {
                            <#ty as #runtime::TaggedRecord>::from_raw(__this.__ptr.get())
                        })
                    } else {
                        ::std::result::Result::Err(__value)
                    }
                }
            }

            #[allow(deprecated)]
            impl #borrowed_handle_imp ::std::convert::TryFrom<&#ref_lifetime #name #handle_args>
                for &#ref_lifetime #ty #borrowed_handle_bounds
            {
                type Error = #tag_name;

                #[inline]
                fn try_from(__value: &#ref_lifetime #name #handle_args) -> ::std::result::Result<Self, Self::Error> {
                    let __tag = __value.tag();
                    if __tag == #tag_name::#ident {
                        // SAFETY: tag verified #ty; handle and #ty share transparent NonNull layout.
                        ::std::result::Result::Ok(unsafe {
                            &*(__value as *const #name #handle_args).cast::<#ty>()
                        })
                    } else {
                        ::std::result::Result::Err(__tag)
                    }
                }
            }

            #[allow(deprecated)]
            impl #owned_imp ::std::convert::From<#ty> for #owned_name #owned_args #owned_bounds {
                #[inline]
                fn from(__value: #ty) -> Self {
                    Self::#ident(__value)
                }
            }

            #[allow(deprecated)]
            impl #owned_imp ::std::convert::TryFrom<#owned_name #owned_args> for #ty #owned_bounds {
                type Error = #owned_name #owned_args;

                #[inline]
                fn try_from(__value: #owned_name #owned_args) -> ::std::result::Result<Self, Self::Error> {
                    match __value {
                        #owned_name::#ident(__inner) => ::std::result::Result::Ok(__inner),
                        __other => ::std::result::Result::Err(__other),
                    }
                }
            }

            #[allow(deprecated)]
            impl #borrowed_imp ::std::convert::TryFrom<&#ref_lifetime #owned_name #owned_args>
                for &#ref_lifetime #ty #borrowed_bounds
            {
                type Error = #tag_name;

                #[inline]
                fn try_from(__value: &#ref_lifetime #owned_name #owned_args) -> ::std::result::Result<Self, Self::Error> {
                    match __value {
                        #owned_name::#ident(__inner) => ::std::result::Result::Ok(__inner),
                        __other => ::std::result::Result::Err(__other.tag()),
                    }
                }
            }

            #[allow(deprecated)]
            impl #borrowed_imp ::std::convert::From<&#ref_lifetime #ty>
                for #borrowed_name #borrowed_args #borrowed_bounds
            {
                #[inline]
                fn from(__value: &#ref_lifetime #ty) -> Self {
                    Self::#ident(__value)
                }
            }

            #[allow(deprecated)]
            impl #borrowed_imp ::std::convert::TryFrom<#borrowed_name #borrowed_args>
                for &#ref_lifetime #ty #borrowed_bounds
            {
                type Error = #tag_name;

                #[inline]
                fn try_from(__value: #borrowed_name #borrowed_args) -> ::std::result::Result<Self, Self::Error> {
                    match __value {
                        #borrowed_name::#ident(__inner) => ::std::result::Result::Ok(__inner),
                        __other => ::std::result::Result::Err(__other.tag()),
                    }
                }
            }
        }
    });

    // Derived standard traits for handle, owned enum, and borrowed enum.
    let trait_impls = generate_traits(
        &item,
        name,
        &owned_name,
        &borrowed_name,
        &tag_name,
        &handle_generics,
        &owned_generics,
        &borrowed_generics,
        &variants,
        &derives,
        ptr_eq_shortcut,
    );

    let owned_where = owned_generics.where_clause.as_ref();
    let borrowed_where = borrowed_generics.where_clause.as_ref();
    let handle_where = handle_generics.where_clause.as_ref();
    let owned_params = &owned_generics.params;
    let borrowed_params = &borrowed_generics.params;
    let handle_params = &handle_generics.params;

    Ok(quote! {
        /// Discriminant enum for [`#name`].
        #[derive(
            ::std::marker::Copy,
            ::std::clone::Clone,
            ::std::fmt::Debug,
            ::std::cmp::PartialEq,
            ::std::cmp::Eq,
            ::std::cmp::PartialOrd,
            ::std::cmp::Ord,
            ::std::hash::Hash,
        )]
        #[repr(#repr_ty)]
        #vis enum #tag_name {
            #(#tag_variant_decls,)*
        }

        // SAFETY: #tag_name is a fieldless #[repr(#repr_ty)] enum.
        unsafe impl #runtime::Tag for #tag_name {
            type Repr = #repr_ty;
        }

        #[allow(deprecated)]
        impl ::std::convert::From<#tag_name> for #repr_ty {
            #[inline]
            fn from(__tag: #tag_name) -> Self {
                __tag as Self
            }
        }

        #[allow(deprecated)]
        impl ::std::convert::TryFrom<#repr_ty> for #tag_name {
            type Error = #repr_ty;

            #[inline]
            fn try_from(__value: #repr_ty) -> ::std::result::Result<Self, Self::Error> {
                match __value {
                    #(#try_from_repr_arms,)*
                    _ => ::std::result::Result::Err(__value),
                }
            }
        }

        #unit_ptr_impl

        /// Ordinary owning enum corresponding to [`#name`].
        #vis enum #owned_name<#owned_params> #owned_where {
            #(#owned_variant_decls,)*
        }

        #[allow(deprecated)]
        impl #owned_imp #owned_name #owned_args #owned_bounds {
            /// Return the discriminant of this value.
            #[inline]
            #vis fn tag(&self) -> #tag_name {
                match self {
                    #(#owned_tag_arms,)*
                }
            }

            /// Borrow this owning enum as a borrowed view enum.
            #[inline]
            #vis fn as_enum(&self) -> #borrowed_name #as_enum_args {
                match self {
                    #(#owned_as_enum_arms,)*
                }
            }
        }

        #[allow(deprecated)]
        impl #handle_imp ::std::clone::Clone for #owned_name #handle_args #handle_bounds {
            #[inline]
            fn clone(&self) -> Self {
                match self {
                    #(#owned_clone_arms,)*
                }
            }
        }

        /// Borrowed view enum whose variants contain references to concrete record owners.
        #vis enum #borrowed_name<#borrowed_params> #borrowed_where {
            #(#borrowed_variant_decls,)*
        }

        #[allow(deprecated)]
        impl #borrowed_imp #borrowed_name #borrowed_args #borrowed_bounds {
            /// Return the discriminant of this borrowed value.
            #[inline]
            #vis fn tag(&self) -> #tag_name {
                match self {
                    #(#borrowed_tag_arms,)*
                }
            }
        }

        impl #borrowed_imp ::std::marker::Copy for #borrowed_name #borrowed_args #borrowed_bounds {}

        impl #borrowed_imp ::std::clone::Clone for #borrowed_name #borrowed_args #borrowed_bounds {
            #[inline]
            fn clone(&self) -> Self {
                *self
            }
        }

        #(#item_attrs)*
        #[repr(transparent)]
        #vis struct #name<#handle_params> #handle_where {
            __ptr: #runtime::__private::TaggedPtr,
            __marker: ::std::marker::PhantomData<#owned_name #handle_args>,
        }

        #[allow(deprecated)]
        impl #handle_imp #name #handle_args #handle_bounds {
            #[doc(hidden)]
            const __DATARC_ASSERT_TAGS: () = {
                #(#tag_asserts)*
            };

            /// Return whether both handles share the same underlying allocation.
            #[inline]
            #vis fn ptr_eq(&self, __other: &Self) -> bool {
                ::std::ptr::eq(self.__ptr.get().as_ptr(), __other.__ptr.get().as_ptr())
            }

            /// Read the immutable discriminant stored in the allocation header.
            #[inline]
            #vis fn tag(&self) -> #tag_name {
                let () = Self::__DATARC_ASSERT_TAGS;
                // SAFETY: every live handle points to a tagged allocation with
                // a valid #tag_name at HEADER_OFFSET.
                unsafe { #runtime::__private::read_tag::<#tag_name>(self.__ptr.get()) }
            }

            /// Borrow this handle as an enum of references to the concrete record owners.
            /// References borrowed from the returned enum may escape with the lifetime of `self`.
            #[inline]
            #vis fn as_enum(&self) -> #borrowed_name #as_enum_args {
                match self.tag() {
                    #(#as_enum_arms,)*
                }
            }

            /// Consume the handle and transfer ownership into the ordinary owning enum
            /// without allocating or updating reference counts.
            #[inline]
            #vis fn into_enum(self) -> #owned_name #handle_args {
                let __tag = self.tag();
                let __this = ::std::mem::ManuallyDrop::new(self);
                let __ptr = __this.__ptr.get();
                match __tag {
                    #(#into_enum_arms,)*
                }
            }

            /// Clone the underlying record into an ordinary owning enum.
            #[inline]
            #vis fn to_enum(&self) -> #owned_name #handle_args {
                match self.as_enum() {
                    #(#to_enum_arms,)*
                }
            }

            #[cold]
            #[inline(never)]
            unsafe fn __datarc_drop_cold(&mut self) {
                match self.tag() {
                    #(#drop_cold_arms)*
                }
            }
        }

        #top_level_tag_assert

        impl #handle_imp ::std::clone::Clone for #name #handle_args #handle_bounds {
            #[inline]
            fn clone(&self) -> Self {
                // SAFETY: every participating allocation begins with RefCount at offset 0.
                unsafe { #runtime::__private::clone_tagged_ptr(self.__ptr.get()) };
                Self {
                    __ptr: self.__ptr,
                    __marker: ::std::marker::PhantomData,
                }
            }
        }

        impl #handle_imp ::std::ops::Drop for #name #handle_args #handle_bounds {
            #[inline]
            fn drop(&mut self) {
                let () = Self::__DATARC_ASSERT_TAGS;
                // SAFETY: every participating allocation begins with RefCount at offset 0,
                // and self owns one strong reference unit.
                if unsafe { #runtime::__private::release_tagged_ptr(self.__ptr.get()) } {
                    // SAFETY: refcount reached zero with Acquire synchronization.
                    unsafe { self.__datarc_drop_cold() };
                }
            }
        }

        #[allow(deprecated)]
        impl #handle_imp ::std::convert::From<#owned_name #handle_args> for #name #handle_args #handle_bounds {
            #[inline]
            fn from(__enum: #owned_name #handle_args) -> Self {
                let () = Self::__DATARC_ASSERT_TAGS;
                let __ptr = match __enum {
                    #(#from_owned_arms,)*
                };
                Self {
                    // SAFETY: PhantomData<#owned_name> enforces Send/Sync bounds.
                    __ptr: unsafe { #runtime::__private::TaggedPtr::new(__ptr) },
                    __marker: ::std::marker::PhantomData,
                }
            }
        }

        #[allow(deprecated)]
        impl #handle_imp ::std::convert::From<&#owned_name #handle_args> for #name #handle_args #handle_bounds {
            #[inline]
            fn from(__enum: &#owned_name #handle_args) -> Self {
                Self::from(__enum.as_enum())
            }
        }

        #[allow(deprecated)]
        impl #handle_imp ::std::convert::From<#name #handle_args> for #owned_name #handle_args #handle_bounds {
            #[inline]
            fn from(__handle: #name #handle_args) -> Self {
                __handle.into_enum()
            }
        }

        #[allow(deprecated)]
        impl #handle_imp ::std::convert::From<&#name #handle_args> for #owned_name #handle_args #handle_bounds {
            #[inline]
            fn from(__handle: &#name #handle_args) -> Self {
                __handle.to_enum()
            }
        }

        #[allow(deprecated)]
        impl #borrowed_handle_imp ::std::convert::From<&#ref_lifetime #name #handle_args>
            for #borrowed_name #borrowed_args #borrowed_handle_bounds
        {
            #[inline]
            fn from(__handle: &#ref_lifetime #name #handle_args) -> Self {
                __handle.as_enum()
            }
        }

        #[allow(deprecated)]
        impl #borrowed_imp ::std::convert::From<&#ref_lifetime #owned_name #owned_args>
            for #borrowed_name #borrowed_args #borrowed_bounds
        {
            #[inline]
            fn from(__enum: &#ref_lifetime #owned_name #owned_args) -> Self {
                __enum.as_enum()
            }
        }

        #[allow(deprecated)]
        impl #borrowed_handle_imp ::std::convert::From<#borrowed_name #borrowed_args>
            for #name #handle_args #borrowed_handle_bounds
        {
            #[inline]
            fn from(__view: #borrowed_name #borrowed_args) -> Self {
                let () = Self::__DATARC_ASSERT_TAGS;
                let __ptr = match __view {
                    #(#from_borrowed_arms,)*
                };
                Self {
                    // SAFETY: PhantomData<#owned_name> enforces Send/Sync bounds.
                    __ptr: unsafe { #runtime::__private::TaggedPtr::new(__ptr) },
                    __marker: ::std::marker::PhantomData,
                }
            }
        }

        #[allow(deprecated)]
        impl #borrowed_handle_imp ::std::convert::From<#borrowed_name #borrowed_args>
            for #owned_name #handle_args #borrowed_handle_bounds
        {
            #[inline]
            fn from(__view: #borrowed_name #borrowed_args) -> Self {
                match __view {
                    #(#from_borrowed_to_owned_arms,)*
                }
            }
        }

        #(#variant_conversions)*
        #trait_impls
    })
}

#[allow(clippy::too_many_arguments)]
fn generate_traits(
    item: &ItemEnum,
    handle_name: &Ident,
    owned_name: &Ident,
    borrowed_name: &Ident,
    tag_name: &Ident,
    handle_generics: &syn::Generics,
    owned_generics: &syn::Generics,
    borrowed_generics: &syn::Generics,
    variants: &[VariantSpec<'_>],
    derives: &[String],
    ptr_eq_shortcut: bool,
) -> TokenStream {
    let type_params: Vec<&Ident> = item.generics.type_params().map(|p| &p.ident).collect();
    let record_types: Vec<&Type> = variants.iter().filter_map(|v| v.record_ty).collect();
    let eq_type = super::traits::fresh_ident(&item.generics, "__DatarcEq");
    let require_eq = super::traits::fresh_ident(&item.generics, "__datarc_require_eq");
    let assert_eq_fn = super::traits::fresh_ident(&item.generics, "__datarc_assert_eq");
    let hasher_param = super::traits::fresh_ident(&item.generics, "__DatarcHasher");

    let eq_assert_body = quote! {
        fn #require_eq<#eq_type: ::std::cmp::Eq>() {}
        #(#require_eq::<#record_types>();)*
    };

    let with_trait_bounds = |base: &syn::Generics, trait_path: &TokenStream, require_eq_bound: bool| {
        let mut g = base.clone();
        for tp in &type_params {
            g.make_where_clause()
                .predicates
                .push(syn::parse_quote!(#tp: #trait_path));
            if require_eq_bound {
                g.make_where_clause()
                    .predicates
                    .push(syn::parse_quote!(#tp: ::std::cmp::Eq));
            }
        }
        g
    };

    let mut impls = Vec::new();
    for derive in derives {
        match derive.as_str() {
            "Clone" => {}
            "Debug" => {
                let path = quote!(::std::fmt::Debug);
                let hg = with_trait_bounds(handle_generics, &path, false);
                let og = with_trait_bounds(owned_generics, &path, false);
                let bg = with_trait_bounds(borrowed_generics, &path, false);
                let (h_imp, h_args, h_bounds) = hg.split_for_impl();
                let (o_imp, o_args, o_bounds) = og.split_for_impl();
                let (b_imp, b_args, b_bounds) = bg.split_for_impl();
                let fmt_arms = variants.iter().map(|v| {
                    let ident = v.ident;
                    if v.record_ty.is_some() {
                        quote! {
                            Self::#ident(__value) => __f.debug_tuple(stringify!(#ident)).field(__value).finish()
                        }
                    } else {
                        quote!(Self::#ident => __f.write_str(stringify!(#ident)))
                    }
                });
                let fmt_arms2 = fmt_arms.clone();
                impls.push(quote! {
                    #[allow(deprecated)]
                    impl #h_imp ::std::fmt::Debug for #handle_name #h_args #h_bounds {
                        fn fmt(&self, __f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                            ::std::fmt::Debug::fmt(&self.as_enum(), __f)
                        }
                    }
                    #[allow(deprecated)]
                    impl #o_imp ::std::fmt::Debug for #owned_name #o_args #o_bounds {
                        fn fmt(&self, __f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                            match self {
                                #(#fmt_arms,)*
                            }
                        }
                    }
                    #[allow(deprecated)]
                    impl #b_imp ::std::fmt::Debug for #borrowed_name #b_args #b_bounds {
                        fn fmt(&self, __f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                            match self {
                                #(#fmt_arms2,)*
                            }
                        }
                    }
                });
            }
            "PartialEq" => {
                let path = quote!(::std::cmp::PartialEq);
                let hg = with_trait_bounds(handle_generics, &path, ptr_eq_shortcut);
                let og = with_trait_bounds(owned_generics, &path, false);
                let bg = with_trait_bounds(borrowed_generics, &path, false);
                let (h_imp, h_args, h_bounds) = hg.split_for_impl();
                let (o_imp, o_args, o_bounds) = og.split_for_impl();
                let (b_imp, b_args, b_bounds) = bg.split_for_impl();

                let make_handle_cmp = |method: TokenStream, equal_result: bool| {
                    let unequal_result = !equal_result;
                    let ptr_check = ptr_eq_shortcut.then(|| {
                        quote! {
                            #eq_assert_body
                            if self.ptr_eq(__other) {
                                return #equal_result;
                            }
                        }
                    });
                    let arms = variants.iter().map(|v| {
                        let ident = v.ident;
                        match v.record_ty {
                            Some(ty) => quote! {
                                #tag_name::#ident => {
                                    // SAFETY: both handles share tag #ident; transparent layout matches #ty.
                                    let __a = unsafe { &*(self as *const Self).cast::<#ty>() };
                                    let __b = unsafe { &*(__other as *const Self).cast::<#ty>() };
                                    ::std::cmp::PartialEq::#method(__a, __b)
                                }
                            },
                            None => quote!(#tag_name::#ident => #equal_result),
                        }
                    });
                    let ne_lint = (!equal_result).then(|| quote!(#[allow(clippy::partialeq_ne_impl)]));
                    quote! {
                        #[inline]
                        #ne_lint
                        fn #method(&self, __other: &Self) -> bool {
                            #ptr_check
                            let __tag = self.tag();
                            if __tag != __other.tag() {
                                return #unequal_result;
                            }
                            match __tag {
                                #(#arms,)*
                            }
                        }
                    }
                };
                let handle_eq = make_handle_cmp(quote!(eq), true);
                let handle_ne = make_handle_cmp(quote!(ne), false);

                let make_enum_cmp = |method: TokenStream, equal_result: bool| {
                    let unequal_result = !equal_result;
                    let arms = variants.iter().map(|v| {
                        let ident = v.ident;
                        if v.record_ty.is_some() {
                            quote! {
                                (Self::#ident(__a), Self::#ident(__b)) => ::std::cmp::PartialEq::#method(__a, __b)
                            }
                        } else {
                            quote!((Self::#ident, Self::#ident) => #equal_result)
                        }
                    });
                    let ne_lint = (!equal_result).then(|| quote!(#[allow(clippy::partialeq_ne_impl)]));
                    quote! {
                        #[inline]
                        #ne_lint
                        fn #method(&self, __other: &Self) -> bool {
                            match (self, __other) {
                                #(#arms,)*
                                _ => #unequal_result,
                            }
                        }
                    }
                };
                let owned_eq = make_enum_cmp(quote!(eq), true);
                let owned_ne = make_enum_cmp(quote!(ne), false);
                let borrowed_eq = make_enum_cmp(quote!(eq), true);
                let borrowed_ne = make_enum_cmp(quote!(ne), false);

                impls.push(quote! {
                    #[allow(deprecated)]
                    impl #h_imp ::std::cmp::PartialEq for #handle_name #h_args #h_bounds {
                        #handle_eq
                        #handle_ne
                    }
                    #[allow(deprecated)]
                    impl #o_imp ::std::cmp::PartialEq for #owned_name #o_args #o_bounds {
                        #owned_eq
                        #owned_ne
                    }
                    #[allow(deprecated)]
                    impl #b_imp ::std::cmp::PartialEq for #borrowed_name #b_args #b_bounds {
                        #borrowed_eq
                        #borrowed_ne
                    }
                });
            }
            "Eq" => {
                let path = quote!(::std::cmp::Eq);
                let hg = with_trait_bounds(handle_generics, &path, false);
                let og = with_trait_bounds(owned_generics, &path, false);
                let bg = with_trait_bounds(borrowed_generics, &path, false);
                let (h_imp, h_args, h_bounds) = hg.split_for_impl();
                let (o_imp, o_args, o_bounds) = og.split_for_impl();
                let (b_imp, b_args, b_bounds) = bg.split_for_impl();
                impls.push(quote! {
                    #[allow(deprecated)]
                    impl #h_imp ::std::cmp::Eq for #handle_name #h_args #h_bounds {}
                    #[allow(deprecated)]
                    impl #o_imp ::std::cmp::Eq for #owned_name #o_args #o_bounds {}
                    #[allow(deprecated)]
                    impl #b_imp ::std::cmp::Eq for #borrowed_name #b_args #b_bounds {}
                    const _: () = {
                        #[allow(dead_code, deprecated)]
                        fn #assert_eq_fn #h_imp () #h_bounds {
                            #eq_assert_body
                        }
                    };
                });
            }
            "PartialOrd" => {
                let path = quote!(::std::cmp::PartialOrd);
                let hg = with_trait_bounds(handle_generics, &path, ptr_eq_shortcut);
                let og = with_trait_bounds(owned_generics, &path, false);
                let bg = with_trait_bounds(borrowed_generics, &path, false);
                let (h_imp, h_args, h_bounds) = hg.split_for_impl();
                let (o_imp, o_args, o_bounds) = og.split_for_impl();
                let (b_imp, b_args, b_bounds) = bg.split_for_impl();

                let handle_arms = variants.iter().map(|v| {
                    let ident = v.ident;
                    match v.record_ty {
                        Some(ty) => quote! {
                            #tag_name::#ident => {
                                // SAFETY: both handles share tag #ident; transparent layout matches #ty.
                                let __a = unsafe { &*(self as *const Self).cast::<#ty>() };
                                let __b = unsafe { &*(__other as *const Self).cast::<#ty>() };
                                ::std::cmp::PartialOrd::partial_cmp(__a, __b)
                            }
                        },
                        None => quote!(#tag_name::#ident => ::std::option::Option::Some(::std::cmp::Ordering::Equal)),
                    }
                });
                let enum_arms = variants.iter().map(|v| {
                    let ident = v.ident;
                    if v.record_ty.is_some() {
                        quote! {
                            (Self::#ident(__a), Self::#ident(__b)) => ::std::cmp::PartialOrd::partial_cmp(__a, __b)
                        }
                    } else {
                        quote!((Self::#ident, Self::#ident) => ::std::option::Option::Some(::std::cmp::Ordering::Equal))
                    }
                });
                let enum_arms2 = enum_arms.clone();
                let ptr_eq_check = ptr_eq_shortcut.then(|| quote!(#eq_assert_body));
                impls.push(quote! {
                    #[allow(deprecated)]
                    impl #h_imp ::std::cmp::PartialOrd for #handle_name #h_args #h_bounds {
                        #[inline]
                        fn partial_cmp(&self, __other: &Self) -> ::std::option::Option<::std::cmp::Ordering> {
                            #ptr_eq_check
                            let __tag = self.tag();
                            match ::std::cmp::Ord::cmp(&__tag, &__other.tag()) {
                                ::std::cmp::Ordering::Equal => match __tag {
                                    #(#handle_arms,)*
                                },
                                __ord => ::std::option::Option::Some(__ord),
                            }
                        }
                    }
                    #[allow(deprecated)]
                    impl #o_imp ::std::cmp::PartialOrd for #owned_name #o_args #o_bounds {
                        #[inline]
                        fn partial_cmp(&self, __other: &Self) -> ::std::option::Option<::std::cmp::Ordering> {
                            match ::std::cmp::Ord::cmp(&self.tag(), &__other.tag()) {
                                ::std::cmp::Ordering::Equal => match (self, __other) {
                                    #(#enum_arms,)*
                                    _ => ::std::unreachable!(),
                                },
                                __ord => ::std::option::Option::Some(__ord),
                            }
                        }
                    }
                    #[allow(deprecated)]
                    impl #b_imp ::std::cmp::PartialOrd for #borrowed_name #b_args #b_bounds {
                        #[inline]
                        fn partial_cmp(&self, __other: &Self) -> ::std::option::Option<::std::cmp::Ordering> {
                            match ::std::cmp::Ord::cmp(&self.tag(), &__other.tag()) {
                                ::std::cmp::Ordering::Equal => match (self, __other) {
                                    #(#enum_arms2,)*
                                    _ => ::std::unreachable!(),
                                },
                                __ord => ::std::option::Option::Some(__ord),
                            }
                        }
                    }
                });
            }
            "Ord" => {
                let path = quote!(::std::cmp::Ord);
                let hg = with_trait_bounds(handle_generics, &path, false);
                let og = with_trait_bounds(owned_generics, &path, false);
                let bg = with_trait_bounds(borrowed_generics, &path, false);
                let (h_imp, h_args, h_bounds) = hg.split_for_impl();
                let (o_imp, o_args, o_bounds) = og.split_for_impl();
                let (b_imp, b_args, b_bounds) = bg.split_for_impl();

                let handle_arms = variants.iter().map(|v| {
                    let ident = v.ident;
                    match v.record_ty {
                        Some(ty) => quote! {
                            #tag_name::#ident => {
                                // SAFETY: both handles share tag #ident; transparent layout matches #ty.
                                let __a = unsafe { &*(self as *const Self).cast::<#ty>() };
                                let __b = unsafe { &*(__other as *const Self).cast::<#ty>() };
                                ::std::cmp::Ord::cmp(__a, __b)
                            }
                        },
                        None => quote!(#tag_name::#ident => ::std::cmp::Ordering::Equal),
                    }
                });
                let enum_arms = variants.iter().map(|v| {
                    let ident = v.ident;
                    if v.record_ty.is_some() {
                        quote! {
                            (Self::#ident(__a), Self::#ident(__b)) => ::std::cmp::Ord::cmp(__a, __b)
                        }
                    } else {
                        quote!((Self::#ident, Self::#ident) => ::std::cmp::Ordering::Equal)
                    }
                });
                let enum_arms2 = enum_arms.clone();
                impls.push(quote! {
                    #[allow(deprecated)]
                    impl #h_imp ::std::cmp::Ord for #handle_name #h_args #h_bounds {
                        #[inline]
                        fn cmp(&self, __other: &Self) -> ::std::cmp::Ordering {
                            let __tag = self.tag();
                            match ::std::cmp::Ord::cmp(&__tag, &__other.tag()) {
                                ::std::cmp::Ordering::Equal => match __tag {
                                    #(#handle_arms,)*
                                },
                                __ord => __ord,
                            }
                        }
                    }
                    #[allow(deprecated)]
                    impl #o_imp ::std::cmp::Ord for #owned_name #o_args #o_bounds {
                        #[inline]
                        fn cmp(&self, __other: &Self) -> ::std::cmp::Ordering {
                            match ::std::cmp::Ord::cmp(&self.tag(), &__other.tag()) {
                                ::std::cmp::Ordering::Equal => match (self, __other) {
                                    #(#enum_arms,)*
                                    _ => ::std::unreachable!(),
                                },
                                __ord => __ord,
                            }
                        }
                    }
                    #[allow(deprecated)]
                    impl #b_imp ::std::cmp::Ord for #borrowed_name #b_args #b_bounds {
                        #[inline]
                        fn cmp(&self, __other: &Self) -> ::std::cmp::Ordering {
                            match ::std::cmp::Ord::cmp(&self.tag(), &__other.tag()) {
                                ::std::cmp::Ordering::Equal => match (self, __other) {
                                    #(#enum_arms2,)*
                                    _ => ::std::unreachable!(),
                                },
                                __ord => __ord,
                            }
                        }
                    }
                });
            }
            "Hash" => {
                let path = quote!(::std::hash::Hash);
                let hg = with_trait_bounds(handle_generics, &path, false);
                let og = with_trait_bounds(owned_generics, &path, false);
                let bg = with_trait_bounds(borrowed_generics, &path, false);
                let (h_imp, h_args, h_bounds) = hg.split_for_impl();
                let (o_imp, o_args, o_bounds) = og.split_for_impl();
                let (b_imp, b_args, b_bounds) = bg.split_for_impl();

                let hash_arms = variants.iter().map(|v| {
                    let ident = v.ident;
                    if v.record_ty.is_some() {
                        quote! {
                            Self::#ident(__value) => {
                                ::std::hash::Hash::hash(&#tag_name::#ident, __state);
                                ::std::hash::Hash::hash(__value, __state);
                            }
                        }
                    } else {
                        quote! {
                            Self::#ident => ::std::hash::Hash::hash(&#tag_name::#ident, __state)
                        }
                    }
                });
                let hash_arms2 = hash_arms.clone();
                impls.push(quote! {
                    #[allow(deprecated)]
                    impl #h_imp ::std::hash::Hash for #handle_name #h_args #h_bounds {
                        #[inline]
                        fn hash<#hasher_param: ::std::hash::Hasher>(&self, __state: &mut #hasher_param) {
                            ::std::hash::Hash::hash(&self.as_enum(), __state);
                        }
                    }
                    #[allow(deprecated)]
                    impl #o_imp ::std::hash::Hash for #owned_name #o_args #o_bounds {
                        #[inline]
                        fn hash<#hasher_param: ::std::hash::Hasher>(&self, __state: &mut #hasher_param) {
                            match self {
                                #(#hash_arms,)*
                            }
                        }
                    }
                    #[allow(deprecated)]
                    impl #b_imp ::std::hash::Hash for #borrowed_name #b_args #b_bounds {
                        #[inline]
                        fn hash<#hasher_param: ::std::hash::Hasher>(&self, __state: &mut #hasher_param) {
                            match self {
                                #(#hash_arms2,)*
                            }
                        }
                    }
                });
            }
            _ => unreachable!(),
        }
    }

    quote!(#(#impls)*)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_tagged_enums() {
        for (source, expected) in [
            ("enum E {}", "at least one variant"),
            ("enum E { A { x: P } }", "unit variants or single-item tuple"),
            ("enum E { A(P, P) }", "unit variants or single-item tuple"),
            ("enum E { A(Self) }", "instead of `Self`"),
            ("enum E { #[cfg(any())] A(P) }", "conditional variants"),
            ("enum E { A = 1 }", "explicit variant discriminants"),
            ("enum E { A(P), B(P) }", "distinct record type"),
            ("enum E<T> { A(T) }", "bare type parameter"),
            ("#[datarc(owned = E)] enum E { A }", "different names"),
            ("#[datarc(borrowed = E)] enum E { A }", "different names"),
            ("#[datarc(tag = E)] enum E { A }", "different names"),
            (
                "#[datarc(owned = X, borrowed = X)] enum E { A }",
                "different names",
            ),
            ("#[datarc(repr = i8)] enum E { A }", "discriminant repr must be"),
            ("#[datarc(repr = u128)] enum E { A }", "discriminant repr must be"),
            ("#[datarc(repr = u8, repr = u16)] enum E { A }", "only once"),
            ("#[datarc(eq(ptr_eq))] enum E { A }", "requires deriving PartialEq"),
            ("#[datarc(eq(hash))] enum E { A }", "expected `ptr_eq`"),
            ("#[datarc(unknown)] enum E { A }", "expected `repr"),
        ] {
            let err = expand(TokenStream::new(), syn::parse_str(source).unwrap())
                .unwrap_err()
                .to_string();
            assert!(err.contains(expected), "{source}: {err}");
        }

        // 256 variants fit in u8; 257 variants exceed u8.
        let v256 = (0..256).map(|i| format_ident!("V{i}"));
        assert!(expand(
            TokenStream::new(),
            syn::parse2(quote!(enum E { #(#v256,)* })).unwrap()
        )
        .is_ok());

        let v257 = (0..257).map(|i| format_ident!("V{i}"));
        let err = expand(
            TokenStream::new(),
            syn::parse2(quote!(enum E { #(#v257,)* })).unwrap(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("exceeding the 256 capacity"), "{err}");

        // 257 variants succeed with repr = u16.
        let v257_u16 = (0..257).map(|i| format_ident!("V{i}"));
        assert!(expand(
            quote!(repr = u16),
            syn::parse2(quote!(enum E { #(#v257_u16,)* })).unwrap()
        )
        .is_ok());
    }
}
