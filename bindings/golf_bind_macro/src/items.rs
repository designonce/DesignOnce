/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! `#[enumeration]`, `#[function]` and `module!`.

use proc_macro2::Ident;
use proc_macro2::TokenStream;
use quote::ToTokens;
use quote::format_ident;
use quote::quote;
use syn::ItemEnum;
use syn::Path;
use syn::Token;
use syn::Type;
use syn::bracketed;
use syn::parse::Parse;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;

use crate::class::body_fn;
use crate::class::docs;
use crate::class::enumeration_checks;
use crate::class::js_method;
use crate::class::py_method;
use crate::class::read_method;
use crate::stub;

fn wraps(args: TokenStream) -> syn::Result<Type> {
    let mut wraps = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("wraps") {
            wraps = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error("expected `wraps = <API type>`"))
        }
    });
    syn::parse::Parser::parse2(parser, args.clone())?;
    wraps.ok_or_else(|| syn::Error::new(args.span(), "expected `wraps = <API type>`"))
}

pub fn enumeration(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let api = wraps(args)?.to_token_stream();
    let e: ItemEnum = syn::parse2(item)?;
    let name = &e.ident;
    let enum_docs = docs(&e.attrs);
    let variants = e
        .variants
        .iter()
        .map(|v| v.ident.clone())
        .collect::<Vec<_>>();
    let variant_docs = e
        .variants
        .iter()
        .map(|v| docs(&v.attrs))
        .collect::<Vec<_>>();
    let documented = variants
        .iter()
        .zip(&variant_docs)
        .map(|(v, d)| quote!(#(#d)* #v))
        .collect::<Vec<_>>();
    let py_name = format_ident!("Py{}", name);
    let js_name = format_ident!("Js{}", name);
    let python_name = name.to_string();
    let stub = stub::enumeration(name, &variants, &enum_docs);
    let stub_name = format_ident!("__PY_STUB_{}", name);
    let python_only_name = format_ident!("__PYTHON_ONLY_{}", name);
    Ok(quote! {
        #[allow(non_upper_case_globals)]
        pub const #python_only_name: bool = false;

        #(#enum_docs)*
        #[cfg(feature = "python")]
        #[::pyo3::pyclass(eq, eq_int, hash, frozen, from_py_object, name = #python_name, module = "golf_py")]
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub enum #py_name {
            #(#documented),*
        }

        #[cfg(feature = "python")]
        impl crate::__convert::Enumeration for #py_name {}

        #[cfg(feature = "python")]
        impl ::core::convert::From<#api> for #py_name {
            fn from(v: #api) -> Self {
                match v {
                    #(<#api>::#variants => #py_name::#variants),*
                }
            }
        }

        #[cfg(feature = "python")]
        impl ::core::convert::From<#py_name> for #api {
            fn from(v: #py_name) -> Self {
                match v {
                    #(#py_name::#variants => <#api>::#variants),*
                }
            }
        }

        #[allow(non_upper_case_globals)]
        pub const #stub_name: &str = #stub;

        #(#enum_docs)*
        #[cfg(feature = "js")]
        #[::wasm_bindgen::prelude::wasm_bindgen(js_name = #name)]
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub enum #js_name {
            #(#documented),*
        }

        #[cfg(feature = "js")]
        impl crate::__convert::Enumeration for #js_name {}

        #[cfg(feature = "js")]
        impl ::core::convert::From<#api> for #js_name {
            fn from(v: #api) -> Self {
                match v {
                    #(<#api>::#variants => #js_name::#variants),*
                }
            }
        }

        #[cfg(feature = "js")]
        impl ::core::convert::From<#js_name> for #api {
            fn from(v: #js_name) -> Self {
                match v {
                    #(#js_name::#variants => <#api>::#variants),*
                }
            }
        }
    })
}

pub fn function(args: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let mut python_only = false;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("python_only") {
            python_only = true;
            Ok(())
        } else {
            Err(meta.error("expected `python_only` or nothing"))
        }
    });
    syn::parse::Parser::parse2(parser, args)?;
    let mut f: syn::ImplItemFn = syn::parse2(item)?;
    let mut m = read_method(&mut f)?;
    m.python_only |= python_only;
    let name = m.name.clone();
    let bodies = format_ident!("__bodies_fn_{}", name);
    let body = body_fn(&m, &quote!(()));
    let py = py_method(&m, &bodies, true, false)?;
    let checks = enumeration_checks(&m);
    let js = (!m.python_only)
        .then(|| js_method(&m, &bodies, true, false))
        .transpose()?
        .map(|js| quote!(#[cfg(feature = "js")] #js));
    let stub = stub::function(&m);
    let stub_name = format_ident!("__PY_STUB_{}", name);
    let python_only_name = format_ident!("__PYTHON_ONLY_{}", name);
    let python_only = m.python_only;
    let body_features = if python_only {
        quote!(feature = "python")
    } else {
        quote!(any(feature = "python", feature = "js"))
    };
    Ok(quote! {
        #[cfg(#body_features)]
        #[allow(non_snake_case, dead_code)]
        mod #bodies {
            use super::*;
            #body
        }

        #[cfg(feature = "python")]
        #py

        #checks

        #[allow(non_upper_case_globals)]
        pub const #stub_name: &str = #stub;

        #[allow(non_upper_case_globals)]
        pub const #python_only_name: bool = #python_only;

        #js
    })
}

/// `module! { classes: [a::X, #[python_only] a::Y, ...], functions: [b::f, ...], python_only:
/// [c::g, ...] }`, where `#[python_only]` marks the classes described `#[class(python_only)]`, and
/// `python_only` lists the functions marked `#[function(python_only)]`.
struct ModuleInput {
    classes: Vec<ClassEntry>,
    functions: Vec<Path>,
    js_only: Vec<Path>,
    python_only: Vec<Path>,
}

struct ClassEntry {
    path: Path,
    python_only: bool,
    js_only: bool,
}

impl Parse for ClassEntry {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let attrs = input.call(syn::Attribute::parse_outer)?;
        if let Some(attr) = attrs
            .iter()
            .find(|a| !a.path().is_ident("python_only") && !a.path().is_ident("js_only"))
        {
            return Err(syn::Error::new(
                attr.span(),
                "expected `#[python_only]` or `#[js_only]`",
            ));
        }
        Ok(ClassEntry {
            path: input.parse()?,
            python_only: attrs.iter().any(|a| a.path().is_ident("python_only")),
            js_only: attrs.iter().any(|a| a.path().is_ident("js_only")),
        })
    }
}

fn list<T: Parse>(input: ParseStream, key: &str) -> syn::Result<Vec<T>> {
    let name: Ident = input.parse()?;
    if name != key {
        return Err(syn::Error::new(name.span(), format!("expected `{key}`")));
    }
    input.parse::<Token![:]>()?;
    let content;
    bracketed!(content in input);
    let items = Punctuated::<T, Token![,]>::parse_terminated(&content)?;
    if input.peek(Token![,]) {
        input.parse::<Token![,]>()?;
    }
    Ok(items.into_iter().collect())
}

impl Parse for ModuleInput {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        Ok(ModuleInput {
            classes: list(input, "classes")?,
            functions: list(input, "functions")?,
            js_only: list(input, "js_only")?,
            python_only: list(input, "python_only")?,
        })
    }
}

/// The path as text, `a::b`.
fn path_text(p: &Path) -> String {
    p.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

/// The path with its last segment prefixed: `a::X` with `Py` is `a::PyX`. A parsed path has a
/// segment, so only an empty one is given back unchanged.
fn prefixed(path: &Path, prefix: &str) -> (Path, Ident) {
    let mut out = path.clone();
    let name = match out.segments.last_mut() {
        Some(last) => {
            let name = last.ident.clone();
            last.ident = format_ident!("{}{}", prefix, name);
            name
        }
        None => format_ident!("{}", prefix),
    };
    (out, name)
}

pub fn module(input: TokenStream) -> syn::Result<TokenStream> {
    let input: ModuleInput = syn::parse2(input)?;
    let classes = input.classes.iter().map(|c| &c.path).collect::<Vec<_>>();
    let py_uses = classes.iter().map(|p| {
        let (path, name) = prefixed(p, "Py");
        quote!(pub use crate::#path as #name;)
    });
    let js_uses = input.classes.iter().filter(|c| !c.python_only).map(|c| {
        let (path, name) = prefixed(&c.path, "Js");
        quote!(pub use crate::#path as #name;)
    });
    let py_classes: Vec<_> = input
        .classes
        .iter()
        .filter(|c| !c.js_only)
        .map(|c| &c.path)
        .collect();
    let names = py_classes
        .iter()
        .map(|p| prefixed(p, "").1)
        .collect::<Vec<_>>();
    let all_functions = input
        .functions
        .iter()
        .chain(&input.python_only)
        .collect::<Vec<_>>();
    let py_functions = all_functions.iter().map(|p| prefixed(p, "py_").0);
    let stubs = py_classes
        .iter()
        .copied()
        .chain(all_functions.iter().copied())
        .map(|p| prefixed(p, "__PY_STUB_").0);
    // Each function is in `python_only` exactly when it is marked so.
    let checks = input
        .functions
        .iter()
        .map(|p| (p, false))
        .chain(input.python_only.iter().map(|p| (p, true)))
        .map(|(p, listed)| {
            let (flag, _) = prefixed(p, "__PYTHON_ONLY_");
            let message = match listed {
                true => "is listed in `python_only:` but not marked `#[function(python_only)]`",
                false => "is marked `#[function(python_only)]` but listed in `functions:`",
            };
            let message = format!("`{}` {message}", path_text(p));
            quote!(
                const _: () = ::core::assert!(crate::#flag == #listed, #message);
            )
        });
    // Each class is marked `#[python_only]` exactly when it is described so.
    let class_checks = input.classes.iter().map(|c| {
        let (flag, _) = prefixed(&c.path, "__PYTHON_ONLY_");
        let listed = c.python_only;
        let message = match listed {
            true => "is marked `#[python_only]` but not described `#[class(python_only)]`",
            false => "is described `#[class(python_only)]` but not marked `#[python_only]`",
        };
        let message = format!("`{}` {message}", path_text(&c.path));
        quote!(
            const _: () = ::core::assert!(crate::#flag == #listed, #message);
        )
    });
    let js_functions = input.functions.iter().chain(&input.js_only).map(|p| {
        let (path, _) = prefixed(p, "js_");
        quote!(pub use crate::#path;)
    });
    Ok(quote! {
        #(#checks)*
        #(#class_checks)*

        #[cfg(feature = "python")]
        pub mod py {
            #(#py_uses)*

            /// Adds every class, function and error class to the Python module.
            pub fn register(
                m: &::pyo3::Bound<'_, ::pyo3::types::PyModule>,
            ) -> ::pyo3::PyResult<()> {
                use ::pyo3::types::PyModuleMethods as _;
                crate::__py::register_errors(m)?;
                #(m.add_class::<#names>()?;)*
                crate::__py::register_pickle(m)?;
                #(m.add_function(::pyo3::wrap_pyfunction!(crate::#py_functions, m)?)?;)*
                ::core::result::Result::Ok(())
            }

        }

        /// The Python module's stub, the text of `golf_py.pyi`.
        pub fn py_stub() -> ::std::string::String {
            [
                crate::PY_STUB_HEADER,
                #(crate::#stubs,)*
            ]
            .concat()
        }

        #[cfg(feature = "js")]
        pub mod js {
            #(#js_uses)*
            #(#js_functions)*
        }
    })
}
