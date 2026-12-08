/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Writes golf's Python and JavaScript bindings from one description of each class.
//!
//! A description is an `impl` block written against golf's own types, in which `self` is the
//! wrapped value. For each class `X` it writes `PyX` (with feature `python`) and `JsX` (with
//! feature `js`), separate types so that both features can be on at once; `module!` gives them
//! their names as `py::X` and `js::X`. See `oss/bindings/golf_bind/README.md`.

mod class;
mod items;
mod stub;
mod ty;

use proc_macro::TokenStream;

/// Writes the Python and JavaScript wrappers of a class from its description.
#[proc_macro_attribute]
pub fn class(args: TokenStream, item: TokenStream) -> TokenStream {
    class::expand(args.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Writes the Python and JavaScript forms of an enumeration of the API.
#[proc_macro_attribute]
pub fn enumeration(args: TokenStream, item: TokenStream) -> TokenStream {
    items::enumeration(args.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Writes the Python and JavaScript forms of a module-level function.
#[proc_macro_attribute]
pub fn function(args: TokenStream, item: TokenStream) -> TokenStream {
    items::function(args.into(), item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Names the classes and functions of the bindings: the modules `py` and `js`, the Python
/// module's registration and its stubs.
#[proc_macro]
pub fn module(input: TokenStream) -> TokenStream {
    items::module(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
