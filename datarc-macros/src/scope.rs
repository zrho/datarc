//! Keep representation and unsafe helpers private even to the invoking module.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::visit_mut::{self, VisitMut};
use syn::{parse_quote, Ident, Path, Visibility};

pub(super) fn wrap(vis: &Visibility, names: &[&Ident], body: TokenStream) -> TokenStream {
    let module = format_ident!("__datarc_{}", names[0]);
    quote! {
        #[allow(non_snake_case)]
        mod #module {
            #[allow(unused_imports)]
            use super::*;

            #body
        }

        #[allow(unused_imports, deprecated)]
        #vis use #module::{#(#names),*};
    }
}

/// Rebase user declarations by one module. Bare names come from the parent
/// import, while explicit relative paths must still denote the original scope.
pub(super) struct InChild;

impl VisitMut for InChild {
    fn visit_visibility_mut(&mut self, vis: &mut Visibility) {
        match vis {
            Visibility::Inherited => *vis = parse_quote!(pub(super)),
            Visibility::Restricted(restricted) if restricted.path.is_ident("self") => {
                *vis = parse_quote!(pub(super));
            }
            Visibility::Restricted(restricted) if restricted.path.is_ident("super") => {
                *vis = parse_quote!(pub(in super::super));
            }
            _ => visit_mut::visit_visibility_mut(self, vis),
        }
    }

    fn visit_path_mut(&mut self, path: &mut Path) {
        visit_mut::visit_path_mut(self, path);
        if path.leading_colon.is_none() && path.segments.len() > 1 {
            let first = &mut path.segments[0].ident;
            if first == "self" {
                *first = Ident::new("super", first.span());
            } else if first == "super" {
                path.segments.insert(0, parse_quote!(super));
            }
        }
    }

    // In <T as super::Trait>::Item the added segment belongs inside the brackets.
    fn visit_type_path_mut(&mut self, ty: &mut syn::TypePath) {
        let len = ty.path.segments.len();
        visit_mut::visit_type_path_mut(self, ty);
        if let Some(qself) = &mut ty.qself {
            qself.position += ty.path.segments.len() - len;
        }
    }

    fn visit_expr_path_mut(&mut self, expr: &mut syn::ExprPath) {
        let len = expr.path.segments.len();
        visit_mut::visit_expr_path_mut(self, expr);
        if let Some(qself) = &mut expr.qself {
            qself.position += expr.path.segments.len() - len;
        }
    }
}
