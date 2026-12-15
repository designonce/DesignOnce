/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The Python stub text of each class, enumeration and function.

use proc_macro2::Ident;
use syn::Attribute;
use syn::Expr;

use crate::class::ClassArgs;
use crate::class::Kind;
use crate::class::Method;
use crate::class::Receiver;
use crate::class::optional_args;
use crate::ty::Ty;

pub fn doc_text(attrs: &[Attribute]) -> Vec<String> {
    attrs
        .iter()
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) if nv.path.is_ident("doc") => match &nv.value {
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) => Some(s.value().trim().to_owned()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn docstring(lines: &[String], indent: &str) -> String {
    match lines {
        [] => String::new(),
        [one] => format!("{indent}\"\"\"{one}\"\"\"\n"),
        [first, rest @ ..] => {
            let rest: String = rest
                .iter()
                .map(|line| match line.is_empty() {
                    true => "\n".to_owned(),
                    false => format!("{indent}{line}\n"),
                })
                .collect();
            format!("{indent}\"\"\"{first}\n{rest}{indent}\"\"\"\n")
        }
    }
}

/// The default `d` of an argument of type `ty`, which the stub names `stub_ty`, as Python writes
/// it: a variant of the argument's enumeration, `Enumeration::Variant`, as `Class.Variant`.
fn default_value(ty: &Ty, stub_ty: &str, d: &Expr) -> String {
    let variant = match (ty, d) {
        (
            Ty::Class {
                name,
                by_ref: false,
            },
            Expr::Path(p),
        ) => {
            let mut segments = p.path.segments.iter().rev();
            match (segments.next(), segments.next()) {
                (Some(variant), Some(owner)) if owner.ident == *name => Some(&variant.ident),
                _ => None,
            }
        }
        _ => None,
    };
    match variant {
        Some(variant) => format!("{stub_ty}.{variant}"),
        None => python_value(d),
    }
}

/// A default value as Python writes it, or `...` where it has no plain Python form.
fn python_value(e: &Expr) -> String {
    match e {
        Expr::Lit(l) => match &l.lit {
            syn::Lit::Bool(b) => match b.value {
                true => "True".into(),
                false => "False".into(),
            },
            syn::Lit::Float(f) => f.base10_digits().to_owned(),
            syn::Lit::Int(i) => i.base10_digits().to_owned(),
            syn::Lit::Str(s) => format!("{:?}", s.value()),
            _ => "...".into(),
        },
        Expr::Unary(syn::ExprUnary {
            op: syn::UnOp::Neg(_),
            expr,
            ..
        }) => format!("-{}", python_value(expr)),
        Expr::Path(p) if p.path.is_ident("None") => "None".into(),
        Expr::Path(p) => {
            let names = p
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>();
            match names.as_slice() {
                [.., ty, constant] => vector_constant(ty, constant).unwrap_or_else(|| "...".into()),
                _ => "...".into(),
            }
        }
        _ => "...".into(),
    }
}

/// `Vector3::Z` and the like as a Python tuple.
fn vector_constant(ty: &str, constant: &str) -> Option<String> {
    let n = match ty {
        "Point3" | "Vector3" => 3,
        "Point2" | "Vector2" => 2,
        _ => return None,
    };
    let one = match constant {
        "ZERO" => None,
        "X" => Some(0),
        "Y" => Some(1),
        "Z" if n == 3 => Some(2),
        _ => return None,
    };
    let items = (0..n)
        .map(|i| match Some(i) == one {
            true => "1.0",
            false => "0.0",
        })
        .collect::<Vec<_>>();
    Some(format!("({})", items.join(", ")))
}

fn arguments(m: &Method) -> String {
    let optional = optional_args(m);
    let receiver = match m.receiver {
        Receiver::None => None,
        _ => Some("self".to_owned()),
    };
    receiver
        .into_iter()
        .chain(m.args.iter().zip(optional).map(|(a, optional)| {
            let ty = if a.name == "highlight" {
                "Sequence[Face | Edge] | None".to_string()
            } else {
                a.ty.py_stub_arg()
            };
            match (optional, &a.default) {
                (true, Some(d)) => format!("{}: {ty} = {}", a.name, default_value(&a.ty, &ty, d)),
                (true, None) => format!("{}: {ty} = None", a.name),
                (false, _) => format!("{}: {ty}", a.name),
            }
        }))
        .collect::<Vec<_>>()
        .join(", ")
}

fn method(m: &Method) -> String {
    let docs = docstring(&doc_text(&m.python_docs()), "        ");
    let ret = m.ret.py_stub_ret();
    let args = arguments(m);
    let body = match docs.is_empty() {
        true => " ...\n".to_owned(),
        false => format!("\n{docs}"),
    };
    let mut out = match m.kind {
        Kind::Constant => format!("    {}: ClassVar[{ret}]\n", m.name),
        Kind::Constructor => {
            let args = match args.is_empty() {
                true => "self".to_owned(),
                false => format!("self, {args}"),
            };
            format!("    def __init__({args}) -> None:{body}")
        }
        Kind::Repr => "    def __repr__(self) -> str: ...\n".to_owned(),
        Kind::Getter => format!("    @property\n    def {}(self) -> {ret}:{body}", m.name),
        Kind::Method => match m.receiver {
            Receiver::None => format!(
                "    @staticmethod\n    def {}({args}) -> {ret}:{body}",
                m.name
            ),
            _ => format!("    def {}({args}) -> {ret}:{body}", m.name),
        },
    };
    if let Some(dunder) = m.operator {
        out.push_str(&format!("    def {dunder}({args}) -> {ret}: ...\n"));
    }
    out
}

pub fn class(name: &Ident, options: &ClassArgs, methods: &[Method], docs: &[Attribute]) -> String {
    let mut out = match &options.sequence {
        Some(item) => format!("class {name}(Sequence[{}]):\n", item.name),
        None => format!("class {name}:\n"),
    };
    out.push_str(&docstring(&doc_text(docs), "    "));
    out.extend(methods.iter().filter(|m| !m.js_only).map(method));
    if options.eq {
        out.push_str("    def __eq__(self, other: object) -> bool: ...\n");
    }
    if options.hash {
        out.push_str("    def __hash__(self) -> int: ...\n");
    }
    if let Some(item) = &options.sequence {
        let item = &item.name;
        out.push_str("    def __len__(self) -> int: ...\n");
        out.push_str(&format!(
            "    def __iter__(self) -> Iterator[{item}]: ...\n"
        ));
        out.push_str(&format!(
            "    @overload\n    def __getitem__(self, index: int) -> {item}: ...\n    @overload\n    def __getitem__(self, index: slice) -> {name}: ...\n"
        ));
    }
    if methods.iter().all(|m| m.js_only) && !options.eq && options.sequence.is_none() {
        out.push_str("    ...\n");
    }
    out.push('\n');
    out
}

pub fn enumeration(name: &Ident, variants: &[Ident], docs: &[Attribute]) -> String {
    let mut out = format!("class {name}:\n");
    out.push_str(&docstring(&doc_text(docs), "    "));
    out.extend(
        variants
            .iter()
            .map(|v| format!("    {v}: ClassVar[{name}]\n")),
    );
    out.push('\n');
    out
}

pub fn function(m: &Method) -> String {
    let docs = docstring(&doc_text(&m.docs), "    ");
    let body = match docs.is_empty() {
        true => " ...\n".to_owned(),
        false => format!("\n{docs}"),
    };
    format!(
        "def {}({}) -> {}:{body}\n",
        m.name,
        arguments(m),
        m.ret.py_stub_ret()
    )
}

#[cfg(test)]
mod tests {
    use quote::format_ident;

    use super::*;

    #[test]
    fn an_enumeration_default_is_its_variant() {
        let ty = Ty::Class {
            name: format_ident!("FilletSide"),
            by_ref: false,
        };
        let default: Expr = syn::parse_quote!(api::FilletSide::Front);
        assert_eq!(
            default_value(&ty, "FilletSide", &default),
            "FilletSide.Front"
        );
    }

    #[test]
    fn a_path_default_that_is_not_a_variant_of_the_enumeration_has_no_python_form() {
        let ty = Ty::Class {
            name: format_ident!("FilletSide"),
            by_ref: false,
        };
        let default: Expr = syn::parse_quote!(Default::default);
        assert_eq!(default_value(&ty, "FilletSide", &default), "...");
    }
}
